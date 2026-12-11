//! Which 8x8 blocks stay lit when the supply cannot cover every block of a grid.
use super::tests_support::*;

/// Behaviour: with a shortage, the blocks served are the ones the shuffled visiting order reaches first while the supply lasts. Why: the original shuffles the 8 blocks of the row with `std::random_shuffle` over the process-wide generator (fresh start: 4 7 3 1 2 6 0 5), then grants each block in that order only if its demand fits what is left. With 1100 available, 300 (block 4) and 400 (block 3) fit, then 600 (block 1) and 500 (block 2) no longer do, while the unshuffled order would have lit blocks 1 and 2.
#[test]
fn shortage_lights_the_blocks_the_shuffle_reaches_first() {
    framework::libcxx::rs_default_reset();
    let r = Rig::new();
    r.wire_row(3, 45, 4);
    r.add_plant(&plant(4, 4, 1000, 3), 0);
    let needs = [(1, 600i16), (2, 500), (3, 400), (4, 300)];
    for (block, need) in needs {
        r.sim.st.borrow_mut().consumption_map[block * 8 + 2][4] = need;
    }
    r.sim.update_power_grid(4, 4);
    let lit: Vec<usize> =
        needs.iter().map(|&(b, _)| b).filter(|&b| r.supplied(i32::try_from(b).unwrap() * 8 + 2, 4)).collect();
    assert_eq!(lit, vec![3, 4]);
    assert_eq!(r.sim.powered_consumer_count(), 2);
    assert_eq!(r.sim.grid_demand(), 1800, "every touched block adds its demand, served or not");
    assert_eq!(r.sim.grid_consumption(), 1100, "a refused block means the whole supply counts as used");
}

/// Behaviour: updating a grid draws exactly one block shuffle from the shared generator. Why: the original resets its random iterator over the 8 blocks once, which is one `random_shuffle` of 8 elements (8 outputs of the Mersenne generator from the fresh start, one of them rejected by the range check); the next draw after the update is therefore 2715962298.
#[test]
fn grid_update_consumes_one_block_shuffle() {
    framework::libcxx::rs_default_reset();
    let r = Rig::new();
    r.wire_row(3, 45, 4);
    r.add_plant(&plant(4, 4, 1000, 3), 0);
    r.sim.update_power_grid(4, 4);
    assert_eq!(framework::libcxx::rs_default_next(), 2_715_962_298);
}
