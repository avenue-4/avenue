# av-lib: behaviours of the original

What each SC4Lib class does in the game, read from the original (`tools/sc4ref.py src/dis`), and the
test that pins it. Files: `O` behaviour_occupant.rs, `F` behaviour_occupant_filters.rs.
"Not testable yet" says what the facade (av-testkit) or the port lacks. The frozen fixture tests of the
crate (oracle_*.rs and the `tests_*` modules in src/, frozen) cover several rows bit-exactly; they
are named where they are the only cover.

## Occupant base (cSC4Occupant, SC4Occupant.cpp)

| Behaviour | Test |
|---|---|
| Faces: IGZSerializable, cISC4Occupant, cIGZUnknown, then the property holder's cISCExemplarPropertyHolder / cISCPropertyHolder; type 0x74758925, flag 4 (visible), CLSID 0xa9bc9ab6 | O `a_new_occupant_answers_its_faces_and_starts_visible` |
| Init posts 0x99ef1140 (occupant, IsFlagSet(4), GetType, 0) once; Shutdown posts 0x99ef1141 once | O `init_and_shutdown_post_the_occupant_messages` |
| SetHighlight posts 0xe6e85114 (old, new) when initialized, 0x99ef1145 with `post`, nothing for the same value | O `set_highlight_posts_the_old_and_new_values` |
| SetVisibility flips flag 4, posts 0x99ef1145 with `post` | O `set_visibility_flips_flag_4_and_posts_the_change` |
| 0x99ef1146 is MessageSend with a placeable object, else MessagePost; GetOrCreatePlaceableObject makes one object | O `moved_is_sent_at_once_only_with_a_placeable_object` |
| AddOccupantGroup stores a new group in 0xaa1dd396 and posts 0xebff18a3 with it; IsOccupantGroup / GetOccupantGroups | O `add_occupant_group_stores_the_group_and_posts_it` |
| SetFlag / ClearFlag / IsFlagSet (every bit), one flag byte | O `flags_set_clear_and_test_every_bit` |
| Removal counters per flag; CanRemove | O `removal_flags_count_per_flag`; fixture `tests_removal_flags` |
| Write v4 (removal, highlight, flags & 0xdd, type, bbox, holder); Read marks loaded; a loaded occupant's Init is SetHighlight(0, false) (no 0x99ef1140) | O `the_save_record_round_trips_and_a_loaded_occupant_inits_silently` (the holder's properties: not testable yet, RamOStream has no WriteVariant) |
| GetBoundingCityCells floors (min + 0.01, max - 0.01) / 16 | fixture `tests_removal_flags` |
| IsOccupantGroup / GetOccupantGroups of an exemplar key through SL::spRM | not testable yet through the facade (needs an exemplar with 0xaa1dd396 by key) |

## Occupant filters (SC4OccupantFilter.cpp)

| Behaviour | Test |
|---|---|
| Every filter answers IGZSerializable, cIGZUnknown, cISC4OccupantFilter and its CLSID | F `each_filter_class_answers_its_faces_and_class_id` |
| Base: IsOccupantTypeIncluded of GetType (true); type filter one type; vector filter all when empty; hashed none when empty | F `type_filters_include_by_occupant_type` |
| Default filter: out for QI 0x4a10afc2 / 0x8a139184, groups 16919/16904/16925, properties 0x49512a09, 0x8a15f1bd, bool 0xcaa45670 | F `the_default_filter_leaves_out_underground_and_hidden_occupants` (B0339) |
| Realistic filter: lot base textures of a lot in state 1 hidden; group 0x5001 while +0x15 false; signposts / text decals | F `the_realistic_filter_hides_lot_textures_of_lots_in_state_1` (B0339) |
| Network filter: GetNetworkFlag & mask (0x1fff) | F `the_network_filter_wants_a_network_flag_in_its_mask` (B0339) |
| SC4GetOccupantViewLevel: subway 2, pipe 3, groups 2, plain 1; view level filter | F `the_view_level_filter_sorts_surface_subway_and_pipes` (B0339) |
| String specification: names by prefix, levels | F `the_string_filter_matches_types_by_name` |
| Read / Write of every filter | fixture `occupant_filter::tests` |
