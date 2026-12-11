//! The property id that the occupant's property check answers for was wrong; `0x88690002` is not the correct id.

use av_networks::network_occupant::PROP_ALWAYS_PRESENT;

/// The property-check method answers true for the id `0x88696402` without consulting the exemplar holder.
/// `0x88690002` is an id that is never used.
#[test]
fn has_property_always_present_id_is_the_original_immediate() {
    assert_eq!(PROP_ALWAYS_PRESENT, 0x8869_6402);
}
