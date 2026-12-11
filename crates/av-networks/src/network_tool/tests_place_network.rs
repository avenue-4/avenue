//! Regression case R-O0-01f: replays a fixed 8 x 6 city of cells with a fixed set of drags and checks the printed lines against a recorded expected output.
//! Cell info comes from a prepared table, so the cache never computes entries on demand.
//! Iteration order and bucket count follow libc++'s unordered container layout.
//! The type-info field is 2 for type 10 and 1 for type 3, set up in [`with_s_network_type_ids`].
use super::*;

struct Hooks01f;
impl NetworkToolHooks for Hooks01f {
    fn compute_and_store_cell_info(&self, _tool: &NetworkTool, _id: u32) -> bool {
        false
    }
}
fn mix(x: u32, z: u32) -> u32 {
    let mut h = x.wrapping_mul(0x9e37_79b1) ^ z.wrapping_mul(0x85eb_ca77);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae3d);
    h ^ (h >> 16)
}
fn tool_reset(order: &mut Vec<u32>) -> NetworkTool {
    order.clear();
    let t = NetworkTool::blank();
    t.set_hooks(Rc::new(Hooks01f));
    with_s_network_type_ids(|ids| {
        ids[10].pen_width = 2;
        ids[3].pen_width = 1;
    });
    t.store_cell_count_x(8);
    t.store_cell_count_z(6);
    for z in 0..6u32 {
        for x in 0..8u32 {
            let h = mix(x, z);
            if !(z == 2 || x == 3) && h % 7 == 3 {
                continue;
            }
            let mut c = NetworkCellInfo { words_00: [x, z, h & 0x7ff], ..NetworkCellInfo::default() };
            c.words_18[0] = (h >> 9) & 1;
            c.neighborhoods[10] = TileNeighborhoodCompact(((h >> 3) & 0x0703_0503).cast_signed());
            c.neighborhoods[3] = TileNeighborhoodCompact(((h >> 5) & 0x0f0f_0f0f).cast_signed());
            c.byte_58 = (h >> 24) as u8;
            c.set_byte_at(0x5a, u8::from(h % 13 == 0));
            t.store_cell_info(x | z << 16, c);
            order.push(x | z << 16);
        }
    }
    t
}

/// [`PlaceNetwork`] returns true immediately when there is no dragged step, before touching any state.
#[test]
fn r_o0_01f_place_network_without_steps_is_true() {
    let mut order = Vec::new();
    let t = tool_reset(&mut order);
    t.store_building(7);
    assert!(t.place_network(true, None, false, false, 3));
    assert_eq!(t.building(), 7);
}
