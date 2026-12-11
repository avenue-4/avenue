//! Puzzle piece (intersection tool) hovering over a transit-enabled lot.
//! The elevation lookup takes the first occupant of a neighbouring cell. On a TE lot that occupant is the lot's own, and its interface query fails. The code then calls `HasAnyNetworkFlag` through the null pointer, which is a known crash. The pointer is only checked later, when released.
//! This port skips that cell instead (an owner-approved divergence), so the vertex is not network-flagged and the placement proceeds to its normal accept/reject.
use super::*;

use crate::fakes::Val;
use crate::fakes::{
    FakeLotManager, FakeNetworkOccupantInterface, FakeOccupantInterface, FakeOccupantManagerInterface,
    FakeTerrainInterface,
};

const W: i32 = 17;

fn tool_with(occupant_at: (i32, i32), occ: Rc<dyn OccupantInterface>) -> NetworkTool {
    let t = NetworkTool::blank();
    t.store_cell_count_x(16);
    t.store_cell_count_z(16);
    t.store_vert_count_x(W);
    t.store_vert_count_z(W);
    let ter = FakeTerrainInterface::new("ter");
    ter.ret("GetAltitude_2", 7.5f32);
    let lm = FakeLotManager::new("lm");
    // A non-zero adjustment range, so the neighbour cells are looked at.
    lm.on("GetLotVertexAltitudeAdjustmentRange", |c| {
        c.out(2, u64::from((-1.0f32).to_bits()));
        c.out(3, u64::from(2.0f32.to_bits()));
    });
    let om = FakeOccupantManagerInterface::new("om");
    om.on("GetFirstOccupantByStandardCityCell_2", move |c| {
        let (x, z) = (c.int(1).trunc::<i32>(), c.int(2).trunc::<i32>());
        c.ret = Val::Int(0);
        if (x, z) == occupant_at {
            if let Some(slot) = c.any_mut::<Option<Rc<dyn OccupantInterface>>>(0) {
                *slot = Some(occ.clone());
            }
            c.ret = Val::Int(1);
        }
    });
    *t.terrain.borrow_mut() = Some(ter);
    *t.occupant_manager.borrow_mut() = Some(om);
    *t.lot_manager.borrow_mut() = Some(lm);
    t.store_network_flags(0x40);
    t
}

#[test]
fn te_lot_occupant_next_to_the_vertex_does_not_panic_and_is_not_network() {
    let _ = crate::fakes::log_take();
    // The TE lot's occupant: no NetworkOccupantInterface (QI 0xa821ef94 fails).
    let lot_occ = FakeOccupantInterface::new("te_lot");
    // Vertex (5, 4): its four neighbour cells include (5, 4) itself.
    let t = tool_with((5, 4), lot_occ);
    let (mut alt, mut flag) = (-1.0f32, true);
    t.get_elevation_for_reference_plane_vertex(4 * W + 5, &mut alt, &mut flag);
    assert_eq!(alt.to_bits(), 7.5f32.to_bits(), "the terrain altitude is still read");
    assert!(!flag, "a non-network occupant does not flag the vertex");
}

#[test]
fn network_occupant_next_to_the_vertex_still_flags_it() {
    let _ = crate::fakes::log_take();
    let occ = FakeOccupantInterface::new("road");
    let net = FakeNetworkOccupantInterface::new("road_net");
    occ.iid(IID_NETWORK_OCCUPANT_A821, Some(net.clone() as framework::DynObj));
    net.ret("HasAnyNetworkFlag", 1u32);
    let t = tool_with((5, 4), occ);
    let (mut alt, mut flag) = (0.0f32, false);
    t.get_elevation_for_reference_plane_vertex(4 * W + 5, &mut alt, &mut flag);
    assert!(flag, "the original's path for a real network occupant is unchanged");
}
