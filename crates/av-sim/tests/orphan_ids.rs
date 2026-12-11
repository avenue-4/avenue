//! B0056/B0057: the neighbour city position properties of `RecalculateNeighborConnectionCapacities`.

use av_sim::traffic_simulator::{PROP_NEIGHBOR_CITY_X, PROP_NEIGHBOR_CITY_Z};

/// Reads the holder's X and Z coordinates from the correct slots when recalculating neighbour connection capacities. An earlier version read from the wrong slots, so no neighbour connection ever received a capacity.
#[test]
fn neighbour_city_position_properties_are_the_original_immediates() {
    assert_eq!(PROP_NEIGHBOR_CITY_X, 0x4a23_576b);
    assert_eq!(PROP_NEIGHBOR_CITY_Z, 0x4a23_576c);
}
