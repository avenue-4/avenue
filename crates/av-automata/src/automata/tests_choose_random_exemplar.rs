//! Chooses a random exemplar for a tile from its occupancy masks (`tile_info_exemplar_masks`).
//! Applies the cell filter, then the layer filter after it, or the layer filter alone when there is no cell filter.
//! No tile (masks of -1) and a zero mask (no cell filter) are handled as special cases.
//! An unknown group and group 0 are each handled separately.
//! The final exemplar is picked uniformly at random from the candidates.
use super::*;
use av_iface::*;

/// A traffic network map that answers every tile query with one fixed tile (or none).
struct Net(Option<(u32, u32, u32)>);
impl Object for Net {}
impl FakeTrafficNetworkMapInterface for Net {
    fn safe_get_tile_info_at_cell(&self, _x: i32, _z: i32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        self.0.map(|(a, b, c)| Rc::new(MaskTile(a, b, c)) as Rc<dyn TrafficTileInfo>)
    }
}

struct MaskTile(u32, u32, u32);
impl TrafficTileInfo for MaskTile {
    fn network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        unreachable!("network_occupant")
    }
    fn automata(&self) -> Vec<Rc<TrafficAutomaton>> {
        unreachable!("automata")
    }
    fn occupancy_masks(&self) -> (u32, u32, u32) {
        (self.0, self.1, self.2)
    }
    fn trip_edge_density(&self) -> [[u16; 4]; 4] {
        unreachable!("trip_edge_density")
    }
    fn next(&self) -> Option<Rc<dyn TrafficTileInfo>> {
        unreachable!("next")
    }
}

fn exemplar(f0: u32, f4: u32, f8: u32, fc: u32) -> Rc<AutomataManagerExemplarData> {
    Rc::new(AutomataManagerExemplarData {
        filter_a: f0,
        filter_b: f4,
        filter_c: f8,
        layer_mask: fc,
        model_key: PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 },
        name: EngineString::default(),
        automaton_param_48: 0,
        sets_automaton_flag: 0,
        zeroed_54: 0,
        a58: [0; 10],
        occupant_count: 0,
        default_group: 0,
    })
}

const GROUP: u32 = 0x4002;
const SEED: u32 = 0x1234_5678;

/// A manager with three exemplars in GROUP: e0 (masks 1, layer 1), e1 (masks 2, layer 1), e2
/// (masks 1, layer 2); the traffic network answers `SafeGetTileInfoAtCell` with `tile`.
fn manager(tile: Option<(u32, u32, u32)>) -> AutomataManager {
    let m = AutomataManager::zeroed();
    *m.random.borrow_mut() = framework::random::RandomSuper::new(SEED);
    *m.exemplar_data.borrow_mut() =
        vec![exemplar(1, 1, 1, 1 << 1), exemplar(2, 2, 2, 1 << 1), exemplar(1, 1, 1, 1 << 2)];
    m.exemplar_data_map.borrow_mut().insert(GROUP, vec![0, 1, 2]);
    m.put_default_group(GROUP);
    let net = Rc::new(Net(tile));
    *m.traffic_network.borrow_mut() = Some(net as Rc<dyn TrafficNetworkMapInterface>);
    m
}

/// The index of the exemplar the manager handed out.
fn which(m: &AutomataManager, e: Option<Rc<AutomataManagerExemplarData>>) -> Option<usize> {
    let e = e?;
    m.exemplar_data.borrow().iter().position(|x| Rc::ptr_eq(x, &e))
}

/// The pick over `ids` the seeded `RandomUint32Uniform` makes on a fresh manager.
fn expected_pick(ids: &[usize]) -> usize {
    let mut r = framework::random::RandomSuper::new(SEED);
    ids[r.random_uint32_uniform(ids.len().trunc::<u32>()) as usize]
}

#[test]
fn cell_masks_filter_then_layer() {
    // Masks (1, 1, 1): e0 and e2 match; layer 1 keeps e0, layer 2 keeps e2.
    let m = manager(Some((1, 1, 1)));
    assert_eq!(which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(1), 3, 4)), Some(0));
    let m = manager(Some((1, 1, 1)));
    assert_eq!(which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(2), 3, 4)), Some(2));
    // Layer 0: no layer filter over the cell's candidates.
    let m = manager(Some((1, 1, 1)));
    assert_eq!(
        which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(0), 3, 4)),
        Some(expected_pick(&[0, 2]))
    );
    // Masks (2, 2, 2): only e1; layer 2 leaves nothing.
    let m = manager(Some((2, 2, 2)));
    assert_eq!(which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(1), 3, 4)), Some(1));
    let m = manager(Some((2, 2, 2)));
    assert_eq!(which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(2), 3, 4)), None);
    // Masks (4, 4, 4): no exemplar matches.
    let m = manager(Some((4, 4, 4)));
    assert_eq!(which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(0), 3, 4)), None);
}

#[test]
fn each_mask_is_tested_against_its_field() {
    // An exemplar with one field per mask bit only matches the masks in that order.
    let m = manager(Some((1, 2, 4)));
    *m.exemplar_data.borrow_mut() = vec![exemplar(1, 2, 4, 1 << 1), exemplar(4, 2, 1, 1 << 1)];
    m.exemplar_data_map.borrow_mut().insert(GROUP, vec![0, 1]);
    assert_eq!(which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(1), 0, 0)), Some(0));
}

#[test]
fn zero_mask_or_no_tile_or_no_cell_skips_the_cell_filter() {
    // A zero mask: the layer filter alone (e0, e1 on layer 1).
    let m = manager(Some((0, 1, 1)));
    assert_eq!(
        which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(1), 3, 4)),
        Some(expected_pick(&[0, 1]))
    );
    // No tile: masks -1 match every exemplar.
    let m = manager(None);
    assert_eq!(
        which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(1), 3, 4)),
        Some(expected_pick(&[0, 1]))
    );
    // No cell (x or z <= -2): the network is not asked.
    let m = manager(Some((4, 4, 4)));
    assert_eq!(
        which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(1), -2, 4)),
        Some(expected_pick(&[0, 1]))
    );
    let m = manager(Some((4, 4, 4)));
    assert_eq!(which(&m, m.choose_random_exemplar(GROUP, AutomataManager_PopulateLayer(2), 4, -2)), Some(2));
}

#[test]
fn group_zero_and_unknown_group() {
    let m = manager(Some((1, 1, 1)));
    assert_eq!(which(&m, m.choose_random_exemplar(0, AutomataManager_PopulateLayer(2), 3, 4)), Some(2));
    let m = manager(Some((1, 1, 1)));
    assert!(m.choose_random_exemplar(0x4003, AutomataManager_PopulateLayer(1), 3, 4).is_none());
}
