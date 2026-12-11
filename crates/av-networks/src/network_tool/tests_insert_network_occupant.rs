//! Covers inserting a network occupant: the plain occupant, the pre-built piece (exemplar lookup per cell type, the `0x100_0000` rule, the support model of highways and of the other types: one-edge ends, corners with the rotation, the half-cell skip), multi-type pieces and the tail (support structures, flags, list). The fakes log the calls.
use super::*;
use crate::fakes::Val;
use crate::fakes::{FakeNetworkOccupantInterface, FakeTerrainInterface};
use crate::network_manager::PreBuiltModelOccupant;
use av_iface::prelude::ctx;
use std::cell::RefCell as StdRefCell;

#[derive(Default)]
struct Pb {
    support: StdRefCell<Vec<(u32, f32, [f32; 3])>>,
}
impl framework::Object for Pb {
    framework::interfaces! { Pb { dyn PreBuiltModelOccupant } }
}
impl PreBuiltModelOccupant for Pb {
    fn add_model(&self, _e: Option<&Rc<dyn ResExemplarInterface>>, _o: &[f32; 3], _r: u8) {
        unreachable!("AddModel goes through SetExemplarForOccupant's hook")
    }
    fn get_position(&self, pos: &mut [f32; 3]) {
        *pos = [100.0, 5.0, 200.0];
    }
    fn add_support_model(&self, id: u32, value: f32, offset: [f32; 3]) {
        self.support.borrow_mut().push((id, value, offset));
    }
}

struct Hooks {
    occ: Rc<FakeNetworkOccupantInterface>,
    log: StdRefCell<Vec<String>>,
}
impl NetworkToolHooks for Hooks {
    fn create_network_occupant(
        &self,
        _tool: &NetworkTool,
        _cell: &mut NetworkCellInfo,
        out: &mut Option<Rc<dyn NetworkOccupantInterface>>,
        corners: &mut [[f32; 3]; 4],
        clsid: u32,
    ) -> bool {
        self.log.borrow_mut().push(format!("Create {clsid:#x}"));
        *corners = [[1.0, 0.0, 2.0], [3.0, 0.0, 4.0], [5.0, 0.0, 6.0], [7.0, 0.0, 8.0]];
        *out = Some(self.occ.clone());
        true
    }
    fn set_exemplar_for_occupant(
        &self,
        _t: &NetworkTool,
        _o: &Rc<dyn NetworkOccupantInterface>,
        id: u32,
        off: &[f32; 4],
        rot: u8,
        flags: u32,
    ) {
        assert_eq!(off, &[0.0; 4]);
        self.log.borrow_mut().push(format!("SetExemplar {id:#x} {rot:#x} {flags:#x}"));
    }
    fn clear_network_occs_from_cell(
        &self,
        _t: &NetworkTool,
        x: u32,
        z: u32,
        _f: Option<&Rc<dyn OccupantFilterInterface>>,
    ) {
        self.log.borrow_mut().push(format!("ClearOccs {x} {z}"));
    }
    fn recompute_shear_transform(&self, _t: &NetworkTool, _o: &Rc<dyn NetworkOccupantInterface>) {
        self.log.borrow_mut().push("RecomputeShear".into());
    }
    fn compute_and_store_cell_info(&self, _t: &NetworkTool, _id: u32) -> bool {
        false
    }
}

struct Setup {
    tool: NetworkTool,
    hooks: Rc<Hooks>,
    occ: Rc<FakeNetworkOccupantInterface>,
    pb: Rc<Pb>,
    keys: Rc<StdRefCell<Vec<PersistResourceKey>>>,
}

/// A tool of type 0 (type info 0), a fake occupant answering QI(0x49c1a034) with `Pb`, and an
/// `SL::spRM` that has the exemplar of `hit_type`'s try (by order of the calls) or none.
fn setup(hit_on_call: Option<usize>) -> Setup {
    with_s_network_type_ids(|ids| {
        for (i, e) in ids.iter_mut().enumerate() {
            e.exemplar_group = 0x1000 + i.trunc::<u32>();
        }
    });
    let tool = NetworkTool::blank();
    tool.store_type_info(Some(0));
    tool.store_building(1);
    let occ = FakeNetworkOccupantInterface::new("occ");
    let pb = Rc::new(Pb::default());
    occ.iid(CLSID_NETWORK_OCCUPANT_WITH_PRE_BUILT_MODEL, Some(pb.clone() as framework::DynObj));
    framework::concrete_slot::publish_role_as(
        &(occ.clone() as Rc<dyn NetworkOccupantInterface>),
        &(pb.clone() as Rc<dyn PreBuiltModelOccupant>),
    );
    let hooks = Rc::new(Hooks { occ: occ.clone(), log: StdRefCell::new(Vec::new()) });
    tool.set_hooks(hooks.clone());
    let keys = Rc::new(StdRefCell::new(Vec::new()));
    let k = keys.clone();
    let rm = av_iface::sl::FnResourceManager::get_resource(move |key, iid| {
        assert_eq!(iid, IID_ISC_RES_EXEMPLAR);
        k.borrow_mut().push(*key);
        (Some(k.borrow().len() - 1) == hit_on_call)
            .then(|| std::rc::Rc::new(av_testkit::fakes::Opaque) as framework::DynObj)
    });
    ctx().set_rm(Some(rm));
    Setup { tool, hooks, occ, pb, keys }
}

fn cell(types: u32, nb_index: usize, nb: i32) -> NetworkCellInfo {
    let mut c = NetworkCellInfo { words_00: [6, 9, types], ..Default::default() };
    c.neighborhoods[nb_index] = TileNeighborhoodCompact(nb);
    c.set_height(1, 10.0);
    c.set_height(3, 20.0);
    c
}

fn calls(n: &FakeNetworkOccupantInterface) -> Vec<String> {
    let _ = n;
    crate::fakes::log_take().lines().filter(|l| l.starts_with("occ.")).map(std::string::ToString::to_string).collect()
}

#[test]
fn plain_occupant_when_no_exemplar() {
    let s = setup(None);
    let _ = crate::fakes::log_take();
    let mut c = cell(0b11, 0, 0);
    let mut list = Vec::new();
    s.tool.insert_network_occupant(&mut c, &SolvedCell { id: 0x55, rotation: 0x81, cell: 0 }, Some(&mut list));
    // Both cell types were tried with the tool's exemplar group taken from type info 0.
    let keys = s.keys.borrow().clone();
    assert_eq!(keys.len(), 2);
    assert!(keys.iter().all(|k| (k.type_id, k.group_id, k.instance_id) == (0x6534_284a, 0x1000, 0x55)));
    assert_eq!(*s.hooks.log.borrow(), ["Create 0x0", "ClearOccs 6 9"]);
    let l = calls(&s.occ);
    assert_eq!(l[0], "occ.SetQuadDraw(0x55,0x81)");
    // Without the 0x40000000 flag, the quad-triangles step adds 0x2000000 and 0x4000000; then 0x400000 is removed and 0x4000 added (no 0x1000_0000).
    let tail: Vec<&str> = l.iter().map(std::string::String::as_str).filter(|s| s.contains("NetworkFlag(")).collect();
    assert_eq!(
        tail,
        [
            "occ.HasNetworkFlag(0x40000000)",
            "occ.SetNetworkFlag(0x2000000)",
            "occ.SetNetworkFlag(0x4000000)",
            "occ.ClearNetworkFlag(0x400000)",
            "occ.GetNetworkFlag()",
            "occ.SetNetworkFlag(0x4000)",
        ]
    );
    assert_eq!(list.len(), 1);
    assert!(s.pb.support.borrow().is_empty());
    ctx().set_rm(None);
}

#[test]
fn pre_built_highway_piece() {
    // Cell types: road (miss) and highway (hit on the second call).
    let s = setup(Some(1));
    with_s_network_type_info(|v| v[2].vector_150 = vec![77, 88]);
    s.tool.store_preview_tile_offset(1);
    s.occ.ret("GetNetworkFlag", 4u64);
    let _ = crate::fakes::log_take();
    let mut c = cell(0b101, 2, 0x103);
    s.tool.insert_network_occupant(&mut c, &SolvedCell { id: 0x66, rotation: 2, cell: 0 }, None);
    assert_eq!(
        *s.hooks.log.borrow(),
        ["Create 0x49c1a034", "RecomputeShear", "SetExemplar 0x66 0x2 0x1002", "ClearOccs 6 9"]
    );
    let l = calls(&s.occ);
    let flags: Vec<&str> = l.iter().map(std::string::String::as_str).filter(|s| s.contains("NetworkFlag(")).collect();
    // Type 0x103 (two edges, mask 3): adds 0x100_0000; a pre-built piece gets no quad-triangles step.
    assert_eq!(
        flags,
        [
            "occ.ClearNetworkFlag(0x2000000)",
            "occ.ClearNetworkFlag(0x4000000)",
            "occ.SetNetworkFlag(0x8000000)",
            "occ.GetNetworkFlag()",
            "occ.SetNetworkFlag(0x1000000)",
            "occ.ClearNetworkFlag(0x400000)",
            "occ.GetNetworkFlag()",
            "occ.SetNetworkFlag(0x4000)",
        ]
    );
    // A value of 1 in that field picks id 88; 45 degrees at (0, (10 + 20) / 2 - 5, 0).
    assert_eq!(*s.pb.support.borrow(), [(88, f32::from_bits(0x3f49_0fd0), [0.0, 10.0, 0.0])]);
    with_s_network_type_info(|v| v[2].vector_150.clear());
    ctx().set_rm(None);
}

fn one_type(nb: i32, rotation: u8, x: u32) -> Setup {
    let s = setup(Some(0));
    with_s_network_type_info(|v| v[0].vector_150 = vec![5]);
    s.occ.ret("GetNetworkFlag", 1u64).ret("GetAltitude", 30.0f32);
    s.occ.push("GetNormal", Val::obj(Vector3 { x: 0.1, y: 1.0, z: 0.2 }));
    s.occ.push("GetNormal", Val::obj(Vector3 { x: 0.0, y: 0.5, z: -0.5 }));
    let mut c = cell(1, 0, nb);
    c.words_00[0] = x;
    s.tool.insert_network_occupant(&mut c, &SolvedCell { id: 0x77, rotation, cell: 0 }, None);
    with_s_network_type_info(|v| v[0].vector_150.clear());
    ctx().set_rm(None);
    s
}

/// The height of the support model: `max(slope) * -0.65 + (alt - y)`, slopes 0.3 and 1.0.
fn h() -> f32 {
    1.0f32 * -f32::from_bits(0x3f26_6666) + (30.0 - 5.0)
}

#[test]
fn one_edge_end_support_model() {
    let s = one_type(0x3, 0, 6);
    let k = f32::from_bits(0x3f26_6666);
    let (x_low, x_high) = (-4.0f32 * k + -4.0, -4.0f32 * k + 4.0);
    assert_eq!(*s.pb.support.borrow(), [(5, f32::from_bits(0x3f49_0fd0), [x_low, h(), x_high])]);
    let l = crate::fakes::log_take();
    // Without 0x100_0000 on the occupant: the normals are read at corners 1 and 3, and the altitude at pos + offset.
    assert!(l.contains("occ.GetNormal(3,4)\nocc.GetNormal(7,8)\n"), "{l}");
    assert!(
        l.contains(&format!(
            "occ.GetAltitude({},{})",
            crate::fakes::fmt_g(f64::from(x_low + 100.0), 9),
            crate::fakes::fmt_g(f64::from(x_high + 200.0), 9)
        )),
        "{l}"
    );
}

#[test]
fn corner_support_model_follows_the_rotation() {
    let sixteenth = f32::from_bits(0x3e49_0fdb);
    let s = one_type(0x202, 0, 6);
    assert_eq!(*s.pb.support.borrow(), [(5, 12.0 * sixteenth, [-4.0, h(), -4.0])]);
    let s = one_type(0x202, 1, 6);
    assert_eq!(*s.pb.support.borrow(), [(5, 20.0 * sixteenth, [-4.0, h(), -4.0])]);
}

#[test]
fn straight_piece_half_cell_rule() {
    // 0x20002 on an even x with no multi-type neighbour: no support model.
    let s = one_type(0x2_0002, 0, 6);
    assert!(s.pb.support.borrow().is_empty());
    // On an odd x: at the piece's position, angle 0.
    let s = one_type(0x2_0002, 0, 7);
    assert_eq!(*s.pb.support.borrow(), [(5, 0.0, [0.0, h(), 0.0])]);
}

#[test]
fn multi_type_piece_skips_the_support_model() {
    let s = setup(Some(0));
    with_s_network_type_info(|v| v[0].vector_150 = vec![5]);
    s.occ.ret("GetNetworkFlag", 3u64);
    let mut c = cell(1, 0, 0x3);
    s.tool.insert_network_occupant(&mut c, &SolvedCell { id: 1, rotation: 0, cell: 0 }, None);
    assert_eq!(*s.hooks.log.borrow(), ["Create 0x49c1a034", "SetExemplar 0x1 0x0 0x1000", "ClearOccs 6 9"]);
    assert!(s.pb.support.borrow().is_empty());
    with_s_network_type_info(|v| v[0].vector_150.clear());
    ctx().set_rm(None);
}

#[test]
fn support_structures_and_tunnel_flag() {
    let s = setup(None);
    with_s_network_type_info(|v| {
        v[0].supports.insert(
            0x99,
            crate::network_tool_read_data::NetworkSupportStructInfo { ids: vec![], points: vec![0.0; 32] },
        );
    });
    let terrain = FakeTerrainInterface::new("ter");
    terrain.ret("GetAltitude_2", 0.0f32);
    *s.tool.terrain.borrow_mut() = Some(terrain.clone() as Rc<dyn TerrainInterface>);
    s.occ.ret("GetNetworkFlag", 0x1000_0000u64);
    let mut c = cell(1, 0, 0);
    let _ = crate::fakes::log_take();
    s.tool.insert_network_occupant(&mut c, &SolvedCell { id: 0x99, rotation: 0, cell: 0 }, None);
    let l = calls(&s.occ);
    let flags: Vec<&str> = l
        .iter()
        .map(std::string::String::as_str)
        .filter(|s| s.contains("SetNetworkFlag(0x4") || s.contains("0x8000000") || s.contains("Flag(0x4000)"))
        .collect();
    // Corners 1 and 3 are above the terrain (support type 2): adds 0x40000000 and 0x8000000; then the quad-triangles step adds 0x4000000; with the 0x1000_0000 flag, 0x4000 is removed.
    assert_eq!(
        flags,
        [
            "occ.SetNetworkFlag(0x40000000)",
            "occ.SetNetworkFlag(0x8000000)",
            "occ.SetNetworkFlag(0x4000000)",
            "occ.ClearNetworkFlag(0x4000)"
        ]
    );
    with_s_network_type_info(|v| v[0].supports.clear());
    ctx().set_rm(None);
}
