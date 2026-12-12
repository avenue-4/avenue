//! `ConstructSpecializedBridge`, `ConstructParametricBridge`, `InsertBridgePiece`, `AddSuspendedBridgeStructures` and `InsertOccupantsForSolvedCells` on small tools, the generated fakes and a hooks double. The expected pieces are written out by hand from the bridge type's values; the suspension-wire, suspended-tile and column callees, each covered by its own test, are applied to the expectation with the arguments the code passes them.
use super::*;
use crate::fakes::Val;
use crate::fakes::{
    FakeNetworkOccupantInterface, FakeOccupantInterface, FakeOccupantManagerInterface, FakePropertyHolderInterface,
    FakePropertyInterface, FakeResExemplarInterface, FakeTerrainInterface, FakeVariantInterface,
};
use crate::network_tool_read_data::NetworkModelInfo;
use crate::network_tool_read_data::{BridgePiece as SpecPiece, NetworkBridgeSpecialization};
use av_iface::prelude::ctx;
use std::cell::RefCell as StdRefCell;
use std::fmt::Write as _;

type Log = Rc<StdRefCell<Vec<String>>>;

#[derive(Default)]
struct Hooks {
    occ: StdRefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
    log: Log,
}
impl Hooks {
    fn push(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
}
impl NetworkToolHooks for Hooks {
    fn create_network_occupant(
        &self,
        _t: &NetworkTool,
        _c: &mut NetworkCellInfo,
        out: &mut Option<Rc<dyn NetworkOccupantInterface>>,
        _corners: &mut [[f32; 3]; 4],
        clsid: u32,
    ) -> bool {
        self.push(format!("Create {clsid:#x}"));
        *out = self.occ.borrow().clone();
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
        self.push(format!("SetExemplar {id:#x} [{} {} {} {}] {rot} {flags}", off[0], off[1], off[2], off[3]));
    }
    fn clear_network_occs_from_cell(
        &self,
        _t: &NetworkTool,
        x: u32,
        z: u32,
        _f: Option<&Rc<dyn OccupantFilterInterface>>,
    ) {
        self.push(format!("ClearOccs {x} {z}"));
    }
    fn compute_and_store_cell_info(&self, _t: &NetworkTool, _id: u32) -> bool {
        false
    }
    fn insert_network_occupant(
        &self,
        _t: &NetworkTool,
        cell: &mut NetworkCellInfo,
        s: &SolvedCell,
        list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
    ) {
        self.push(format!(
            "InsertNetworkOccupant {},{} id={:#x} 59={} list={}",
            cell.x(),
            cell.z(),
            s.id,
            cell.byte_at(0x59),
            list.is_some()
        ));
    }
    fn get_network_vertex_ht(&self, _t: &NetworkTool, v: i32) -> f32 {
        (v % 1000).to_f32_lossy() + if v >= 100_000 { 0.5 } else { 0.0 }
    }
    fn add_cell_preview(&self, _t: &NetworkTool, c: &NetworkCellInfo, s: &SolvedCell) {
        self.push(format!(
            "AddCellPreview {},{} id={:#x} h=[{} {} {} {}] 59={}",
            c.x(),
            c.z(),
            s.id,
            c.height(0),
            c.height(1),
            c.height(2),
            c.height(3),
            c.byte_at(0x59)
        ));
    }
    fn preview_add_untextured_selection(
        &self,
        _t: &NetworkTool,
        p: &GridPoint<i32>,
        color: u32,
        h: Option<&[f32; 4]>,
        alt: f32,
        flat: bool,
    ) {
        let h = h.expect("heights");
        self.push(format!(
            "Untextured {},{} {color:#x} h=[{} {} {} {}] {alt} {flat}",
            p.x, p.y, h[0], h[1], h[2], h[3]
        ));
    }
}

fn tool(hooks: &Rc<Hooks>) -> NetworkTool {
    let t = NetworkTool::blank();
    t.store_type_info(Some(0));
    t.set_hooks(hooks.clone());
    t
}

fn set_bridge_type(bt: NetworkBridgeTypeInfo) {
    with_s_network_type_info(|v| v[0].bridge_types = vec![bt]);
}

fn one_cell_steps(t: &NetworkTool, n: u32, z: u32) {
    *t.dragged_steps.borrow_mut() = (0..n).map(|i| DraggedStep { first: i, last: i, kind: 0 }).collect();
    *t.dragged_cells.borrow_mut() = (0..n).map(|i| GridPoint { x: i, y: z }).collect();
}

fn bridge(first: u32, last: u32, altitude: f32) -> Bridge {
    Bridge {
        network_type: 0,
        first_step: first,
        last_step: last,
        bridge_type: 0,
        altitude,
        reference_altitude: altitude,
        land_bridge: 0,
        pieces: Vec::new(),
    }
}

fn sp(height: f32, a: u32, b: u8, value: f32, kind: i32) -> SpecPiece {
    SpecPiece { height, a, b, value, kind }
}

// ---- ConstructSpecializedBridge ----

#[test]
fn specialized_bridge_rotation_0_closes_the_suspension_at_the_end() {
    let hooks = Rc::new(Hooks::default());
    let t = tool(&hooks);
    let mut bt = NetworkBridgeTypeInfo::new_zeroed();
    bt.models_per_span = 1;
    bt.floats_104 = [0.25, 0.5, 3.0];
    bt.floats_120[7] = 2.0;
    set_bridge_type(bt);
    // With drag direction 2: r = (1 + 3) % 4 = 0, cells walked up, side 1, and the first reference
    // span vertex is 1.
    t.store_drag_direction(2);
    *t.dragged_steps.borrow_mut() = (0..3).map(|i| DraggedStep { first: i, last: i, kind: 0 }).collect();
    *t.dragged_cells.borrow_mut() =
        vec![GridPoint { x: 10, y: 5 }, GridPoint { x: 11, y: 5 }, GridPoint { x: 12, y: 5 }];
    let spec = NetworkBridgeSpecialization {
        pieces: vec![sp(1.0, 0x10, 1, 4.0, 0), sp(2.0, 0x11, 2, 5.0, 1), sp(3.0, 0x12, 3, 6.0, 2)],
        heights: vec![0.0, 1.0, 2.0, 3.0],
    };
    let mut b = bridge(0, 2, 100.0);
    t.construct_specialized_bridge(&mut b, &spec);

    let p0 = BridgePiece {
        column_height: 4.0,
        x: 10,
        z: 5,
        model_id: 0x10,
        rotation: 1,
        deck_altitude: 103.0,
        corner_heights: [101.0, 100.0, 100.0, 101.0],
        ..Default::default()
    };
    let p1 = BridgePiece {
        column_height: 5.0,
        x: 11,
        z: 5,
        model_id: 0x11,
        rotation: 2,
        deck_altitude: 104.0,
        corner_heights: [102.0, 101.0, 101.0, 102.0],
        cable: [1.0; 4],
        suspension_height_factor: 3.0,
        suspension_flags: 5,
        ..Default::default()
    };
    let p2 = BridgePiece {
        column_height: 6.0,
        x: 12,
        z: 5,
        model_id: 0x12,
        rotation: 3,
        deck_altitude: 105.0,
        corner_heights: [103.0, 102.0, 102.0, 103.0],
        cable: [1.0; 4],
        suspension_height_factor: 3.0,
        suspension_flags: 1,
        ..Default::default()
    };
    let mut exp = vec![p0, p1, p2];
    // The pylon of step 1 opened the suspension (no wires yet); the end of step 2 closes it:
    // rows 1 - 1 + 2, the type's sag, mode 2 (pylon then end).
    NetworkTool::plot_bridge_suspension_wires(&mut exp[1..], 2, 1, 0.5, 2);
    assert_eq!(b.pieces, exp);
    assert!(b.pieces[1].cable.iter().chain(b.pieces[2].cable.iter()).any(|&c| c < 1.0), "the wires were plotted");
}

#[test]
fn specialized_bridge_rotation_3_walks_down_with_parity_flags() {
    let hooks = Rc::new(Hooks::default());
    let t = tool(&hooks);
    let mut bt = NetworkBridgeTypeInfo::new_zeroed();
    bt.models_per_span = 3;
    bt.floats_104 = [0.25, 0.5, 3.0];
    set_bridge_type(bt);
    // With drag direction 0: r = 3, walked from `last` down, side 2, and the reference span vertex
    // 3 is 2.
    t.store_drag_direction(0);
    *t.dragged_steps.borrow_mut() = vec![DraggedStep { first: 0, last: 2, kind: 0 }];
    *t.dragged_cells.borrow_mut() =
        vec![GridPoint { x: 20, y: 1 }, GridPoint { x: 21, y: 1 }, GridPoint { x: 22, y: 1 }];
    let spec = NetworkBridgeSpecialization {
        pieces: vec![sp(0.0, 1, 0, -1.0, 1), sp(0.0, 2, 1, -1.0, 0), sp(0.0, 3, 2, -1.0, 0)],
        heights: vec![5.0, 7.0],
    };
    let mut b = bridge(0, 0, 10.0);
    t.construct_specialized_bridge(&mut b, &spec);
    let xs: Vec<u32> = b.pieces.iter().map(|p| p.x).collect();
    assert_eq!(xs, [22, 21, 20]);
    let rot: Vec<u8> = b.pieces.iter().map(|p| p.rotation).collect();
    assert_eq!(rot, [3, 0, 1]);
    // The pylon: side 2 | 4, and (j == 0) ^ (r == 3) is false: 8.
    assert_eq!(b.pieces[0].suspension_flags, 0xe);
    assert_eq!(b.pieces[0].cable, [1.0; 4]);
    // Before the step closes no suspension is open: plain pieces.
    assert_eq!((b.pieces[1].suspension_flags, b.pieces[1].cable, b.pieces[2].suspension_flags), (0, [0.0; 4], 0));
    for p in &b.pieces {
        assert_eq!(p.corner_heights, [17.0, 17.0, 15.0, 15.0]);
    }
}

#[test]
fn specialized_bridge_nothing_when_first_is_past_last() {
    let hooks = Rc::new(Hooks::default());
    let t = tool(&hooks);
    set_bridge_type(NetworkBridgeTypeInfo::new_zeroed());
    let mut b = bridge(3, 2, 0.0);
    t.construct_specialized_bridge(&mut b, &NetworkBridgeSpecialization::default());
    assert!(b.pieces.is_empty());
}

// ---- ConstructParametricBridge ----

fn parametric_type() -> NetworkBridgeTypeInfo {
    let mut bt = NetworkBridgeTypeInfo::new_zeroed();
    bt.models_per_span = 1;
    bt.span_count = 1;
    bt.models_18 = vec![NetworkModelInfo { id: 0x21, flags: 1 }];
    bt.floats_30 = vec![6.0];
    bt.floats_98 = vec![1.0, 2.0];
    bt.floats_b0 = vec![0.5];
    bt.models_60 = vec![NetworkModelInfo { id: 0x41, flags: 2 }];
    bt.floats_78 = vec![7.0];
    bt.value_48 = 0x30;
    bt.byte_4c = 1;
    bt.floats_104 = [0.25, 0.5, 3.0];
    bt.floats_120[3] = 9.0;
    bt.floats_120[7] = 2.0;
    bt
}

fn head(x: u32) -> BridgePiece {
    BridgePiece {
        column_height: 6.0,
        x,
        z: 7,
        model_id: 0x21,
        rotation: 1,
        deck_altitude: 101.5,
        corner_heights: [98.0, 99.0, 99.0, 98.0],
        ..Default::default()
    }
}
fn tail(x: u32) -> BridgePiece {
    BridgePiece {
        column_height: 6.0,
        x,
        z: 7,
        model_id: 0x21,
        rotation: 3,
        deck_altitude: 101.5,
        corner_heights: [99.0, 98.0, 98.0, 99.0],
        ..Default::default()
    }
}
fn deck(x: u32, rot: u8) -> BridgePiece {
    BridgePiece {
        kind: 2,
        column_height: -1.0,
        x,
        z: 7,
        model_id: 0x30,
        rotation: rot,
        deck_altitude: 102.0,
        corner_heights: [100.0; 4],
        ..Default::default()
    }
}
fn tower(x: u32) -> BridgePiece {
    BridgePiece {
        kind: 1,
        column_height: 7.0,
        x,
        z: 7,
        model_id: 0x41,
        rotation: 2,
        deck_altitude: 111.0,
        corner_heights: [100.0; 4],
        ..Default::default()
    }
}
fn suspended(mut p: BridgePiece, flags: u8) -> BridgePiece {
    p.suspension_flags = flags;
    p.cable = [1.0; 4];
    p.suspension_height_factor = 3.0;
    p
}

#[test]
fn parametric_bridge_without_towers_is_ends_and_deck() {
    let hooks = Rc::new(Hooks::default());
    let t = tool(&hooks);
    set_bridge_type(parametric_type());
    t.store_drag_direction(2);
    one_cell_steps(&t, 4, 7);
    let mut b = bridge(0, 3, 100.0);
    t.construct_parametric_bridge(&mut b);
    // Deck rotation (0x4c + 2j) % 4 with j = 0 on one-cell steps; no suspension, no cables.
    assert_eq!(b.pieces, vec![head(0), deck(1, 1), deck(2, 1), tail(3)]);
    assert!(b.pieces.iter().all(|p| p.cables.is_empty()));
}

#[test]
fn parametric_bridge_towers_and_suspension_wires() {
    let hooks = Rc::new(Hooks::default());
    let t = tool(&hooks);
    let mut bt = parametric_type();
    bt.byte_4c = 0;
    bt.count_5c = 1;
    bt.value_50 = 1;
    bt.float_58 = 1.0;
    bt.values_110 = [1, 5, 1, 1];
    set_bridge_type(bt);
    t.store_drag_direction(2);
    one_cell_steps(&t, 5, 7);
    let mut b = bridge(0, 4, 100.0);
    t.construct_parametric_bridge(&mut b);
    // Span 0..4: v14 = 4, two towers at most (half), moved in by floor(5 / 4 * 1) = 1, then
    // one tower: the first at 1, the next 2 on (3), none past v11 = 3.
    let mut exp = vec![
        suspended(head(0), 1),
        suspended(tower(1), 5),
        suspended(deck(2, 0), 1),
        suspended(tower(3), 5),
        suspended(tail(4), 1),
    ];
    NetworkTool::plot_bridge_suspension_wires(&mut exp[..], 2, 1, 0.5, 0);
    NetworkTool::plot_bridge_suspension_wires(&mut exp[1..], 3, 1, 0.25, 1);
    NetworkTool::plot_bridge_suspension_wires(&mut exp[3..], 2, 1, 0.5, 2);
    assert_eq!(b.pieces, exp);
}

#[test]
fn parametric_bridge_cables_only_with_the_cable_block() {
    for with_cables in [false, true] {
        let hooks = Rc::new(Hooks::default());
        let t = tool(&hooks);
        let mut bt = parametric_type();
        bt.block_read = u32::from(with_cables);
        bt.value_1ac = 2;
        // Start-to-end cables of the first PlotBridgeCables along the deck (x 48 to 8, z 8).
        bt.vector_pairs_14c[2][0] = [40.0, 0.0, 0.0];
        bt.vector_pairs_14c[2][1] = [40.0, 0.0, 0.0];
        set_bridge_type(bt);
        t.store_drag_direction(2);
        one_cell_steps(&t, 4, 7);
        let mut b = bridge(0, 3, 100.0);
        t.construct_parametric_bridge(&mut b);
        let n: usize = b.pieces.iter().map(|p| p.cables.len()).sum();
        assert_eq!(n > 0, with_cables, "cables: {n}");
        assert_eq!(b.pieces.len(), 4);
    }
}

// ---- AddSuspendedBridgeStructures / InsertBridgePiece ----

/// `AddPart` recorded with the bits of every vertex it uses.
fn record_parts(o: &FakeNetworkOccupantInterface) -> Log {
    let log: Log = Rc::default();
    let l = log.clone();
    o.on("AddPart", move |c| {
        let (pp, up, tp, fl) =
            (c.int(0).wrap::<usize>(), c.int(1).wrap::<usize>(), c.int(2).wrap::<usize>(), c.int(3).trunc::<u32>());
        // SAFETY: the port passes slices alive for the call (Arg::Ptr of their first element)
        // holding every vertex the triangle indexes.
        let tri = unsafe { *(tp as *const [u32; 3]) };
        let mut s = format!("{fl:x} {tri:?}");
        for k in 0..=*tri.iter().max().unwrap() as usize {
            // SAFETY: the logged vertex array holds an element for every index of the triangle (k <= max index).
            let pk = unsafe { (pp as *const [f32; 3]).add(k) };
            // SAFETY: as above for the uv array.
            let uk = unsafe { (up as *const [f32; 2]).add(k) };
            // SAFETY: `pk` and `uk` are inside those arrays.
            let p = unsafe { *pk };
            // SAFETY: as above.
            let u = unsafe { *uk };
            let _ = write!(
                s,
                " {:08x} {:08x} {:08x}|{:08x} {:08x}",
                p[0].to_bits(),
                p[1].to_bits(),
                p[2].to_bits(),
                u[0].to_bits(),
                u[1].to_bits()
            );
        }
        l.borrow_mut().push(s);
    });
    log
}

fn suspension_setup() -> (NetworkTool, NetworkCellInfo) {
    let hooks = Rc::new(Hooks::default());
    let t = tool(&hooks);
    let mut bt = NetworkBridgeTypeInfo::new_zeroed();
    bt.floats_120[0] = 0.0;
    bt.floats_120[1] = 1.5;
    bt.floats_120[2] = 2.0;
    bt.values_110[2] = 7;
    bt.values_110[3] = 9;
    set_bridge_type(bt);
    t.store_vert_count_x(10);
    t.store_cell_width(16.0);
    let mut c = NetworkCellInfo::default();
    // Corners (0, 0), (0, 16), (16, 16), (16, 0) in metres.
    for (k, v) in [0u32, 10, 11, 1].iter().enumerate() {
        c.set_word_at(0xb0 + 4 * k, *v);
    }
    (t, c)
}

fn suspension_piece(flags: u8) -> BridgePiece {
    BridgePiece {
        suspension_flags: flags,
        corner_heights: [1.0, 2.0, 3.0, 4.0],
        cable: [0.5, 0.25, 1.0, 2.0],
        suspension_height_factor: 4.0,
        ..Default::default()
    }
}

/// The `AddSuspendedTileStructures` calls of one pass of side 1 without a pylon (corners a, b
/// moved 2 m towards c), on `o`.
fn expected_plain_pass(
    o: &dyn NetworkOccupantInterface,
    a: (f32, f32),
    b: (f32, f32),
    base: (f32, f32),
    h: (f32, f32),
    len: f32,
) {
    let mut q = [[0f32; 3]; 4];
    for (i, p) in [a, b, a, b].iter().enumerate() {
        q[i] = [p.0, 0.0, p.1];
    }
    let mut uv = [[0.0, 0.0], [1.0, 0.0], [0.0, 0.0], [1.0, 0.0]];
    add_suspended_tile_structures(o, &mut q, &mut uv, len, base.0, h.0, base.1, h.1, 7, 9);
}

#[test]
fn suspended_structures_by_flags() {
    let (t, c) = suspension_setup();
    // flags 0: nothing.
    let o = FakeNetworkOccupantInterface::new("o");
    let got = record_parts(&o);
    t.add_suspended_bridge_structures(&*o, &suspension_piece(0), &c, 0);
    assert!(got.borrow().is_empty());

    // Side 1 (order 0 1 2 3): pass 0 corners 0, 1 towards 3; pass 1 corners 2, 3 towards 1.
    let e = FakeNetworkOccupantInterface::new("e");
    let want = record_parts(&e);
    expected_plain_pass(&*e, (2.0, 0.0), (2.0, 16.0), (2.5, 3.5), (2.0, 1.0), 16.0);
    let pass0 = want.borrow().len();
    expected_plain_pass(&*e, (14.0, 16.0), (14.0, 0.0), (4.5, 5.5), (4.0, 8.0), 16.0);
    assert!(pass0 > 0);
    for (flags, range) in [(1u8, 0..want.borrow().len()), (1 | 0x10, pass0..want.borrow().len()), (1 | 8, 0..pass0)] {
        let o = FakeNetworkOccupantInterface::new("o");
        let got = record_parts(&o);
        t.add_suspended_bridge_structures(&*o, &suspension_piece(flags), &c, 0);
        assert_eq!(*got.borrow(), want.borrow()[range].to_vec(), "flags {flags:#x}");
    }
}

#[test]
fn suspended_structures_pylon_splits_at_the_middle() {
    let (t, c) = suspension_setup();
    // Side 2 (order 1 2 3 0) with a pylon, second pass skipped: corners 1 (0, 16) and 2
    // (16, 16) moved towards 0 (0, 0) by 2 in z.
    let e = FakeNetworkOccupantInterface::new("e");
    let want = record_parts(&e);
    let (a, b, m) = ((0.0f32, 14.0f32), (16.0f32, 14.0f32), (8.0f32, 14.0f32));
    let mut q = [[a.0, 0.0, a.1], [m.0, 0.0, m.1], [a.0, 0.0, a.1], [m.0, 0.0, m.1]];
    let mut uv = [[0.0, 0.0], [0.5, 0.0], [0.0, 0.0], [0.5, 0.0]];
    // Bases 2 + 1.5 and 1.5 + 3, middle 4; heights 0.25 * 4, then the height itself, 1 * 4.
    add_suspended_tile_structures(&*e, &mut q, &mut uv, 16.0, 3.5, 1.0, 4.0, 4.0, 7, 9);
    for (i, p) in [m, b, m, b].iter().enumerate() {
        q[i][0] = p.0;
        q[i][2] = p.1;
    }
    add_suspended_tile_structures(&*e, &mut q, &mut uv, 16.0, 4.0, 4.0, 4.5, 4.0, 7, 9);
    let o = FakeNetworkOccupantInterface::new("o");
    let got = record_parts(&o);
    t.add_suspended_bridge_structures(&*o, &suspension_piece(2 | 4 | 8), &c, 0);
    assert!(!want.borrow().is_empty());
    assert_eq!(*got.borrow(), *want.borrow());
}

struct PieceSetup {
    t: NetworkTool,
    hooks: Rc<Hooks>,
    occ: Rc<FakeNetworkOccupantInterface>,
    parts: Log,
    cell: NetworkCellInfo,
}

/// A building tool with a bridge occupant at (5, 50, 7), terrain at 20 everywhere, water at
/// `water`, an occupant manager answering 1 and an spRM with or without the exemplar.
fn piece_setup(water: f32, exemplar: Option<Rc<FakeResExemplarInterface>>) -> PieceSetup {
    let hooks = Rc::new(Hooks::default());
    let t = tool(&hooks);
    let mut bt = NetworkBridgeTypeInfo::new_zeroed();
    // Rotation 1's outline (floats 8..16) of `floats_d0`; `floats_e8` another.
    bt.floats_d0 = (0..32).map(framework::cast::ToFloat::to_f32_lossy).collect();
    bt.floats_e8 = (0..32).map(|i| -(i.to_f32_lossy())).collect();
    bt.floats_120[6] = 0.5;
    set_bridge_type(bt);
    t.store_building(1);
    t.store_insert_occupant_arg(0x77);
    let occ = FakeNetworkOccupantInterface::new("occ");
    let oc = FakeOccupantInterface::new("oc");
    oc.on("GetPosition", |c| {
        // SAFETY: the port passes a `&mut [f32; 3]` (Arg::Ptr of its first element).
        unsafe { *(c.int(0).wrap::<usize>() as *mut [f32; 3]) = [5.0, 50.0, 7.0] };
    });
    occ.ret("AsOccupant", Val::obj(oc.clone() as Rc<dyn OccupantInterface>));
    let parts = record_parts(&occ);
    *hooks.occ.borrow_mut() = Some(occ.clone() as Rc<dyn NetworkOccupantInterface>);
    let ter = FakeTerrainInterface::new("ter");
    ter.ret("13", Val::F32(20.0));
    ter.ret("31", Val::F32(water));
    *t.terrain.borrow_mut() = Some(ter.clone() as Rc<dyn TerrainInterface>);
    let om = FakeOccupantManagerInterface::new("om");
    om.ret("InsertOccupant", Val::Int(1));
    *t.occupant_manager.borrow_mut() = Some(om.clone() as Rc<dyn OccupantManagerInterface>);
    let rm = av_iface::sl::FnResourceManager::get_resource(move |key, iid| {
        assert_eq!((key.type_id, key.instance_id, iid), (0x6534_284a, 0x99, IID_ISC_RES_EXEMPLAR));
        exemplar.clone().map(|e| framework::answer!(dyn ResExemplarInterface, e))
    });
    ctx().set_rm(Some(rm));
    let mut cell = NetworkCellInfo { words_00: [3, 4, 1], ..Default::default() };
    for k in 0..4 {
        cell.set_height(k, [12.0, 11.0, 13.0, 14.0][k]);
    }
    let _ = crate::fakes::log_take();
    PieceSetup { t, hooks, occ, parts, cell }
}

fn occ_calls() -> Vec<String> {
    crate::fakes::log_take()
        .lines()
        .filter(|l| l.starts_with("occ.") && !l.starts_with("occ.AsOccupant") && !l.starts_with("occ.AddPart"))
        .map(std::string::ToString::to_string)
        .collect()
}

fn column(top: &[[f32; 3]; 4], bottom: &[[f32; 3]; 4]) -> Vec<String> {
    let e = FakeNetworkOccupantInterface::new("e");
    let log = record_parts(&e);
    NetworkTool::add_support_column_to_occupant(&*e, top, bottom, false);

    log.borrow().clone()
}

#[test]
fn bridge_piece_without_column_with_a_cable() {
    let s = piece_setup(0.0, None);
    let piece = BridgePiece {
        x: 3,
        z: 4,
        model_id: 0x99,
        rotation: 1,
        deck_altitude: 60.0,
        column_height: -1.0,
        cables: vec![BridgeCablePiece { start: [1.0, 2.0, 3.0], end: [4.0, 5.0, 6.0], sag: 0.5, flags: 0x33 }],
        ..Default::default()
    };
    let mut cell = s.cell.clone();
    let mut list = Vec::new();
    s.t.insert_bridge_piece(&piece, &mut cell, 0, Some(&mut list));
    assert_eq!(
        *s.hooks.log.borrow(),
        ["Create 0x49cc1bcd", "SetExemplar 0x99 [0 10 0 5] 1 0", "ClearOccs 3 4"],
        "offset y = +0x24 - position.y; the 4th float is the position's x"
    );
    assert_eq!(
        occ_calls(),
        [
            "occ.SetQuadDraw(0x99,0x1)",
            "occ.ClearNetworkFlag(0x2000000)",
            "occ.ClearNetworkFlag(0x4000000)",
            "occ.SetNetworkFlag(0x8000000)",
            "occ.GetNetworkFlag()",
            "occ.SetNetworkFlag(0x4000)",
            "occ.SetImmovable(0x1)",
        ]
    );
    // Four AddPart of the cable quad (y + sag, y - sag at the start, - / + at the end).
    let parts = s.parts.borrow().clone();
    assert_eq!(parts.len(), 4);
    let b = |v: f32| format!("{:08x}", v.to_bits());
    assert!(parts[0].starts_with("33 [0, 1, 2]"));
    assert!(parts[0].contains(&format!("{} {} {}|{} {}", b(1.0), b(2.5), b(3.0), b(0.0), b(1.0))));
    assert!(parts[3].starts_with("33 [0, 3, 2]"));
    assert!(parts[3].contains(&format!("{} {} {}|{} {}", b(4.0), b(5.5), b(6.0), b(1.0), b(1.0))));
    assert_eq!(cell.byte_at(0x5c), 1);
    assert_eq!(list.len(), 1);
    assert!(Rc::ptr_eq(&list[0], &(s.occ.clone() as Rc<dyn NetworkOccupantInterface>)));
}

#[test]
fn bridge_piece_column_above_dry_ground_and_passage_ceiling() {
    let ex = FakeResExemplarInterface::new("ex");
    let holder = FakePropertyHolderInterface::new("holder");
    ex.ret("AsISCPropertyHolder", Val::obj(holder.clone() as Rc<dyn PropertyHolderInterface>));
    let s = piece_setup(0.0, Some(ex));
    s.occ.ret("GetNetworkFlag", Val::Int(0x1000_0000));
    s.t.store_building(0);
    let piece = BridgePiece {
        x: 3,
        z: 4,
        model_id: 0x99,
        rotation: 1,
        deck_altitude: 60.0,
        column_height: 10.0,
        ..Default::default()
    };
    let mut cell = s.cell.clone();
    s.t.insert_bridge_piece(&piece, &mut cell, 0, None);
    assert_eq!(*s.hooks.log.borrow(), ["Create 0x49cc1bcd", "SetExemplar 0x99 [0 10 0 5] 1 0"]);
    assert_eq!(
        occ_calls(),
        [
            "occ.SetQuadDraw(0x99,0x1)",
            "occ.ClearNetworkFlag(0x2000000)",
            "occ.ClearNetworkFlag(0x4000000)",
            "occ.SetNetworkFlag(0x8000000)",
            "occ.GetNetworkFlag()",
            "occ.ClearNetworkFlag(0x4000)",
            // No 0xabe1b5a3 property: the lowest cell height 11 minus a value from the type.
            "occ.SetPassageCeiling(10.5)",
            "occ.SetImmovable(0x1)",
        ]
    );
    // Top 50 - 10, bottom the lowest corner 20, over rotation 1 of `floats_d0` at (5, 7).
    let top: [[f32; 3]; 4] =
        std::array::from_fn(|i| [8.0 + 2.0 * i.to_f32_lossy() + 5.0, 40.0, 9.0 + 2.0 * i.to_f32_lossy() + 7.0]);
    let bottom = top.map(|p| [p[0], 20.0, p[2]]);
    assert_eq!(*s.parts.borrow(), column(&top, &bottom));
}

/// Sets a bridge piece whose exemplar has the "Bridge Obstruction" property `prop` (`None`: absent) and returns
/// whether the passage ceiling was set (lowest cell height 11 minus the bridge type's stored 0.5 value).
fn passage_ceiling_with_obstruction(prop: Option<bool>) -> bool {
    let ex = FakeResExemplarInterface::new("ex");
    let holder = FakePropertyHolderInterface::new("holder");
    if let Some(value) = prop {
        let var = FakeVariantInterface::new("var");
        var.on("GetValBool", move |c| {
            c.out(0, u64::from(value));
            c.ret = Val::Int(1);
        });
        let pr = FakePropertyInterface::new("prop");
        pr.ret("GetPropertyValue", Val::obj(var as Rc<dyn VariantInterface>));
        holder.on("GetProperty", move |c| {
            c.ret = if c.int(0).trunc::<u32>() == 0xabe1_b5a3 {
                Val::obj(pr.clone() as Rc<dyn PropertyInterface>)
            } else {
                0u64.into()
            };
        });
    }
    ex.ret("AsISCPropertyHolder", Val::obj(holder.clone() as Rc<dyn PropertyHolderInterface>));
    let s = piece_setup(0.0, Some(ex));
    let piece = BridgePiece { x: 3, z: 4, model_id: 0x99, rotation: 1, column_height: -1.0, ..Default::default() };
    let mut cell = s.cell.clone();
    s.t.insert_bridge_piece(&piece, &mut cell, 0, None);
    occ_calls().iter().any(|l| l == "occ.SetPassageCeiling(10.5)")
}

/// Behaviour: a piece whose exemplar has the "Bridge Obstruction" property gets no
/// passage ceiling whatever its value; only a piece without the property gets one.
/// Why: the original `InsertBridgePiece` only tests that `GetProperty(0xabe1b5a3)` is non-null before
/// `SetPassageCeiling`. In `SimCity_1.dat` one exemplar has the value false
/// (`0b0a0000_Road_Wooden_Covered_Bridge_Repeat`), and the original sets no ceiling under it (B0436).
#[test]
fn bridge_piece_obstruction_property_presence_decides() {
    for (prop, ceiling) in [(None, true), (Some(false), false), (Some(true), false)] {
        assert_eq!(passage_ceiling_with_obstruction(prop), ceiling, "property {prop:?}");
    }
}

#[test]
fn bridge_piece_column_into_water() {
    for (water, two) in [(30.0f32, true), (45.0, false)] {
        let s = piece_setup(water, None);
        // A tower piece takes the second outline (`floats_e8`).
        let piece = BridgePiece {
            kind: 1,
            x: 3,
            z: 4,
            model_id: 0x99,
            rotation: 1,
            deck_altitude: 60.0,
            column_height: 10.0,
            ..Default::default()
        };
        let mut cell = s.cell.clone();
        s.t.insert_bridge_piece(&piece, &mut cell, 0, None);
        let top: [[f32; 3]; 4] = std::array::from_fn(|i| {
            [-(8.0 + 2.0 * i.to_f32_lossy()) + 5.0, 40.0, -(9.0 + 2.0 * i.to_f32_lossy()) + 7.0]
        });
        let bottom = top.map(|p| [p[0], 20.0, p[2]]);
        let lim = ((f64::from(water)) + -0.01).to_f32_lossy();
        let mid = top.map(|p| [p[0], if p[1] > lim { lim } else { p[1] }, p[2]]);
        let mut want = Vec::new();
        if two {
            want.extend(column(&top, &mid));
        }
        want.extend(column(&mid, &bottom));
        assert_eq!(*s.parts.borrow(), want, "water {water}");
    }
}

// ---- InsertOccupantsForSolvedCells ----

fn cell_at(x: u32, z: u32, types: u32) -> NetworkCellInfo {
    let mut c = NetworkCellInfo { words_00: [x, z, types], ..Default::default() };
    for k in 0..4 {
        c.set_word_at(0xb0 + 4 * k, 10 * x + k.trunc::<u32>());
    }
    c
}

#[test]
fn solved_cells_building() {
    let hooks = Rc::new(Hooks::default());
    let t = tool(&hooks);
    t.store_building(1);
    with_s_network_type_ids(|ids| {
        for (i, e) in ids.iter_mut().enumerate() {
            e.exemplar_group = 0x1000 + i.trunc::<u32>();
        }
    });
    // Cell 1: no occupant. Cell 2: an immovable occupant on a type-10 cell, one-way 1 != 3.
    // Cell 3: a 0x200000 occupant on types 0 and 2. Cell 4: no cell info.
    let o2 = FakeNetworkOccupantInterface::new("o2");
    o2.on("HasNetworkFlag", |c| c.ret = Val::Int(u64::from(c.int(0) == 0x40_0000)));
    o2.ret("GetOneWayDirections", Val::Int(1));
    let o3 = FakeNetworkOccupantInterface::new("o3");
    let oc3 = FakeOccupantInterface::new("oc3");
    o3.ret("AsOccupant", Val::obj(oc3.clone() as Rc<dyn OccupantInterface>));
    o3.on("HasNetworkFlag", |c| c.ret = Val::Int(u64::from(c.int(0) == 0x20_0000)));
    o3.on("GetConnectionNodeEdgeTypes", |c| {
        c.out(0, 0x5);
        c.out(1, 0x22);
        c.ret = Val::Int(1);
    });
    let mut c2 = cell_at(2, 0, 0x400);
    c2.byte_58 = 3;
    c2.occupant = Some(o2.clone() as Rc<dyn NetworkOccupantInterface>);
    let mut c3 = cell_at(3, 0, 0b101);
    c3.neighborhoods[0] = TileNeighborhoodCompact(0x11);
    c3.neighborhoods[2] = TileNeighborhoodCompact(0x22);
    c3.occupant = Some(o3.clone() as Rc<dyn NetworkOccupantInterface>);
    t.store_cell_info(1, cell_at(1, 0, 1));
    t.store_cell_info(2, c2);
    t.store_cell_info(3, c3);
    let groups: Log = Rc::default();
    let g = groups.clone();
    let rm = av_iface::sl::FnResourceManager::get_resource(move |key, _iid| {
        g.borrow_mut().push(format!("{:#x} {:#x} {:#x}", key.type_id, key.group_id, key.instance_id));
        (key.group_id == 0x1002).then(|| std::rc::Rc::new(av_testkit::fakes::Opaque) as framework::DynObj)
    });
    ctx().set_rm(Some(rm));
    let om = FakeOccupantManagerInterface::new("om");
    ctx().set_occupant_manager(Some(om.clone() as Rc<dyn OccupantManagerInterface>));
    let _ = crate::fakes::log_take();
    let mut cells = vec![
        SolvedCell { id: 0x51, rotation: 0x82, cell: 1 },
        SolvedCell { id: 0x52, rotation: 0, cell: 2 },
        SolvedCell { id: 0x53, rotation: 0x81, cell: 3 },
        SolvedCell { id: 0x54, rotation: 0, cell: 4 },
    ];
    let mut list = Vec::new();
    t.insert_occupants_for_solved_cells(&mut cells, Some(&mut list), false);
    ctx().set_occupant_manager(None);
    let log = crate::fakes::log_take();
    assert_eq!(*hooks.log.borrow(), ["InsertNetworkOccupant 1,0 id=0x51 59=1 list=true"]);
    let o2_calls: Vec<&str> = log.lines().filter(|l| l.starts_with("o2.")).collect();
    assert_eq!(
        o2_calls,
        [
            "o2.HasNetworkFlag(0x200000)",
            "o2.HasNetworkFlag(0x400000)",
            "o2.GetOneWayDirections()",
            "o2.SetOneWayDirections(0x3)",
            "o2.SetUsable(0x0)",
            "o2.SetUsable(0x1)",
        ]
    );
    let rest: Vec<&str> = log
        .lines()
        .filter(|l| (l.starts_with("o3.") || l.starts_with("om.")) && !l.starts_with("o3.AsOccupant"))
        .collect();
    assert_eq!(
        rest,
        [
            "o3.HasNetworkFlag(0x200000)",
            "o3.SetEdgeTypesFlag(0x0,0x11)",
            "o3.SetEdgeTypesFlag(0x2,0x22)",
            "o3.GetConnectionNodeEdgeTypes(ptr,ptr)",
            "o3.GetConnectionPathIDOverride()",
            "o3.SetQuadDraw(0x53,0x81)",
            "o3.SetNetworkFlag(0x8000000)",
            "o3.ClearNetworkFlag(0x2000000)",
            "o3.ClearNetworkFlag(0x4000000)",
            "o3.GetConnectionPathIDOverride()",
            "o3.SetPathIDOverride(0x53)",
            "om.RemoveOccupant(oc3,0x0,0x0)",
            "o3.SetUsable(0x0)",
            "om.InsertOccupant(oc3,0x0)",
            "o3.SetUsable(0x1)",
        ]
    );
    assert_eq!(*groups.borrow(), ["0x6534284a 0x1000 0x53", "0x6534284a 0x1002 0x53"]);
    for id in 1..4 {
        assert_eq!(t.get_cell_info(id, |c| c.byte_at(0x59)), Some(1), "cell {id}");
    }
}

#[test]
fn solved_cells_preview_heights_and_intersections() {
    for (f98, preview_only) in [(0u8, false), (1, true)] {
        let hooks = Rc::new(Hooks::default());
        let t = tool(&hooks);
        t.store_building(f98);
        let mut c1 = cell_at(1, 2, 1);
        c1.set_byte_at(0x5e, 1);
        t.store_cell_info(0x2_0001, c1);
        // The intersection's footprint: (5, 6) has a tile (rotation 0x81) with the field set; (6,
        // 6) has no tile; (7, 6) a tile but without the field; 0x6_0008 no cell info.
        let mut c5 = cell_at(5, 6, 0b101);
        c5.neighborhoods[0] = TileNeighborhoodCompact(1);
        c5.neighborhoods[2] = TileNeighborhoodCompact(1);
        c5.neighborhood_54 = TileNeighborhoodCompact(1);
        t.store_cell_info(0x6_0005, c5);
        let mut c6 = cell_at(6, 6, 1);
        c6.neighborhoods[0] = TileNeighborhoodCompact(1);
        c6.neighborhood_54 = TileNeighborhoodCompact(1);
        t.store_cell_info(0x6_0006, c6);
        let mut c7 = cell_at(7, 6, 1);
        c7.neighborhoods[0] = TileNeighborhoodCompact(1);
        t.store_cell_info(0x6_0007, c7);
        with_s_intersection_rules(|m| {
            let r = m.get_or_insert_with(9, crate::network_intersections::IntRule::default);
            r.bounds = GridRect { x1: 0, y1: 0, x2: 2, y2: 0 };
            r.tile_map_width = 3;
            r.tile_map = vec![1, 0, 1];
            r.tile_defs.insert(
                1,
                crate::network_intersections::TileDef { cell_offset: 0, rotation_4: 0x81, no_check_cell: 1 },
            );
        });
        *t.intersections.borrow_mut() = vec![Intersection {
            rule: 9,
            x: 5,
            z: 6,
            cells: vec![0x6_0005, 0x6_0006, 0x6_0007, 0x6_0008],
            ..Default::default()
        }];
        let mut cells = vec![
            SolvedCell { id: 0x61, rotation: 0, cell: 0x2_0001 },
            SolvedCell { id: 0x62, rotation: 0, cell: 0x9_0009 },
        ];
        t.insert_occupants_for_solved_cells(&mut cells, None, preview_only);
        let set = u8::from(!preview_only);
        // Vertex 10 * x + k, + 100000 + 0x5e (the hook adds 0.5 then).
        let h1 = "h=[10.5 11.5 12.5 13.5]";
        let h5 = "h=[50 51 52 53]";
        // Types 0 and 2 of cell (5, 6), no tile evaluators: untextured at kAltitudeForNetworkType.
        assert_eq!(
            *hooks.log.borrow(),
            [
                format!("AddCellPreview 1,2 id=0x61 {h1} 59={set}"),
                format!("Untextured 5,6 0xff8080ff {h5} 0 false"),
                format!("Untextured 5,6 0xff8080ff {h5} 15.5 false"),
            ],
            "f98 {f98} preview_only {preview_only}"
        );
        for id in [0x2_0001, 0x6_0005, 0x6_0006, 0x6_0007] {
            assert_eq!(t.get_cell_info(id, |c| c.byte_at(0x59)), Some(set), "cell {id:#x}");
        }
        assert_eq!(t.get_cell_info(0x6_0007, |c| c.height(3)), Some(73.0));
    }
}

#[test]
fn underground_base_call_goes_through() {
    // The base body no longer panics; with nothing solved and no intersections it is a no-op.
    let hooks = Rc::new(Hooks::default());
    let t = tool(&hooks);
    t.insert_occupants_for_solved_cells(&mut Vec::new(), None, false);
    assert!(hooks.log.borrow().is_empty());
}

/// Where the far side of a bridge drag stops: `(found, far abutment step)` for a drag over one-cell steps on row 0
/// with water in steps 2..=4, `valid` dragged steps, and a road occupant at x = `road` (if any), walked from step 3.
fn far_abutment(valid: i32, road: Option<i32>) -> (bool, i32) {
    let hooks = Rc::new(Hooks::default());
    let t = tool(&hooks);
    one_cell_steps(&t, 8, 0);
    t.store_valid_step_count(valid);
    t.store_straight_step_count(8);
    let ter = FakeTerrainInterface::new("ter");
    ter.on("CellHasWater", |c| c.ret = Val::Int(u64::from((2..=4).contains(&c.int(0)))));
    *t.terrain.borrow_mut() = Some(ter as Rc<dyn TerrainInterface>);
    let om = FakeOccupantManagerInterface::new("om");
    let occ = FakeOccupantInterface::new("road");
    om.on("GetOccupantsByStandardCityCells_2", move |c| {
        // SAFETY: the port passes the low corner as `&[i32; 2]` (Arg::Ptr of its first element), alive for the call.
        let lo = unsafe { *(c.int(1).wrap::<usize>() as *const [i32; 2]) };
        // SAFETY: the same for the high corner.
        let hi = unsafe { *(c.int(2).wrap::<usize>() as *const [i32; 2]) };
        if road.is_some_and(|x| (lo[0]..=hi[0]).contains(&x)) {
            c.any_mut::<Vec<Rc<dyn OccupantInterface>>>(0)
                .expect("out list")
                .push(occ.clone() as Rc<dyn OccupantInterface>);
            c.ret = Val::Int(1);
        }
    });
    *t.occupant_manager.borrow_mut() = Some(om as Rc<dyn OccupantManagerInterface>);
    let mut last = 3;
    let found = t.walk_to_far_abutment(&mut last, 0);
    (found, last)
}

/// Behaviour: a drag that ends on the first dry step (5) makes no bridge, a drag one step past it puts the far
/// abutment on that dry step, and a road right behind the bank (x 6), or on the stub (x 5), blocks the bridge.
/// Why: the original `SelectBridgeStartAndEnd` requires the far abutment before `validStepCount - 1` and runs
/// `IsStepGoodForBridge` (a one-cell clearance around the step) on it, while the near abutment gets neither test, so
/// the far bank needs one more dragged tile and no network next to it.
#[test]
fn the_far_abutment_needs_one_more_dragged_tile() {
    // The far-abutment walk reads the published rules and hook: hold the original ones while another test changes
    // them.
    let _lock = crate::extension_hooks::test_lock::hold();
    assert_eq!(far_abutment(6, None), (false, 5), "drag ends on the first dry step");
    assert_eq!(far_abutment(7, None), (true, 5), "drag one step past the bank");
    assert_eq!(far_abutment(7, Some(6)), (false, 5), "road right behind the bank");
    assert_eq!(far_abutment(6, Some(5)), (false, 4), "road on the dry step the drag ends on");
}

/// A far-abutment hook walking from the step facts to a shore abutment, as a mod would.
fn shore_abutment_walk(query: &crate::extension_hooks::FarAbutmentQuery<'_>) -> Option<Option<u32>> {
    let valid = query.start as usize + query.steps.len();
    let fact = |s: usize| query.steps[s - query.start as usize];
    let shore_stub = |s: usize| s + 1 == valid && !fact(s).water;
    let far_step = |s: usize| !fact(s).water || (s + 1 < valid && shore_stub(s + 1));
    let mut s = query.start as usize;
    if s >= valid {
        return Some(None);
    }
    loop {
        let f = fact(s);
        if !f.regular || !(far_step(s) || f.good_for_bridge) || !(shore_stub(s) || f.edge_types_ok) {
            return Some(None);
        }
        if !f.water {
            let far = if s + 1 == valid { s - 1 } else { s };
            return Some(u32::try_from(far).ok());
        }
        s += 1;
        if s >= valid {
            return Some(None);
        }
    }
}

/// A far-abutment hook that leaves every walk to the game.
fn leave_to_the_game(_: &crate::extension_hooks::FarAbutmentQuery<'_>) -> Option<Option<u32>> {
    None
}

/// Behaviour: a registered far-abutment hook answering from the step facts puts the far abutment on the shore; a
/// hook leaving the walk to the game keeps the original's.
/// Why: the far-abutment seam lets a mod change where the far abutment goes.
#[test]
fn the_far_abutment_hook_answers_from_the_step_facts() {
    let _lock = crate::extension_hooks::test_lock::hold();
    let cases = [(6, None), (7, None), (7, Some(6)), (6, Some(5))];
    let original: Vec<(bool, i32)> = cases.iter().map(|&(valid, road)| far_abutment(valid, road)).collect();
    crate::extension_hooks::register_bridge_far_abutment_hook(shore_abutment_walk);
    let hooked: Vec<(bool, i32)> = cases.iter().map(|&(valid, road)| far_abutment(valid, road)).collect();
    // A failed walk leaves `last` wherever it stopped: only the found ones must agree on the step.
    let found = |v: &[(bool, i32)]| v.iter().map(|&(ok, step)| (ok, if ok { step } else { -1 })).collect::<Vec<_>>();
    assert_eq!(found(&hooked), [(true, 4), (true, 5), (true, 5), (true, 4)]);
    crate::extension_hooks::register_bridge_far_abutment_hook(leave_to_the_game);
    let left: Vec<(bool, i32)> = cases.iter().map(|&(valid, road)| far_abutment(valid, road)).collect();
    assert_eq!(left, original);
}
