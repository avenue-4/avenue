# av-effects: behaviours of the original

What the effects classes do in the game, read from the original (`tools/sc4ref.py src/dis`), and
the test that pins it. Files: `M` behaviour_manager.rs, `P` behaviour_parser.rs, `R`
behaviour_resource.rs, `L` behaviour_lifecycle.rs, `C` behaviour_components.rs. "Not testable yet" says what the facade (av-testkit) lacks.

## Manager and collection (cSC4EffectsManager, cSC4EffectsCollection)

| Behaviour | Test |
|---|---|
| the interface lookup: 0xc97cf5ce is the collection base (+0xd0); cISC4EffectMaps only after Init | M `the_manager_answers_its_collection_face` |
| Effect names are lowered when filed and when looked up | M `effect_names_are_case_insensitive` |
| Empty or unknown name: no effect | M `empty_and_unknown_names_make_no_effect` |
| Same name and priority replaces; the highest priority not above the detail level (+0xce4, 5) wins | M `the_best_priority_under_the_detail_level_wins` |
| A name whose priorities are all above the detail level makes a silent effect (index -1) | M `an_effect_above_the_detail_level_is_silent` |
| Bindings: AddEffectBinding pairs, EndCollection's map, CreateVisualEffect by (group, instance) | M `bindings_map_resource_ids_to_effects` |
| Stats line: N/A/F/T of the visual pool | M `the_stats_line_counts_the_pool` |
| Tallest building altitude +0x106c, 0 at construction | M `the_tallest_building_altitude_starts_at_zero` |
| A component (type 0) of a visual effect is a particle system made when the effect is activated, inside its zoom range | M `an_effect_starts_its_particle_components` |
| Decal (1), dynamic particle (16) and component types 3..15 of a description | not testable yet: decals and dynamic particles need the terrain view and the ATM fakes (SL::TerrainView, SL::ATM) |
| Init: once; the eleven notifications, AddViewObject(5, 1900), the cheat notification and codes (Snow, HeapCheck with the debug functionality), the maps | L `init_registers_with_the_services_and_shutdown_takes_it_back`, `the_debug_cheat_codes_come_with_the_debug_functionality`, `init_makes_the_effect_maps_and_shutdown_drops_them` |
| LoadAllEffects: `-effects:off` switch, resource {0xea5118b0, 0xea5118b1, 1}, plugin main.fx, every other group | covered by R `the_shipped_effects_resource_loads_into_the_manager` (the same key and merge); the command-line and plugin paths not testable yet (no command line / file system in the facade) |
| Shutdown: notifications, cheat codes and the view object removed, the maps dropped; a second Shutdown does nothing | L `init_registers_with_the_services_and_shutdown_takes_it_back`, `init_makes_the_effect_maps_and_shutdown_drops_them` |
| DoMessage: occupant inserted/removed, zoom, rotation, render properties, tick, cheats, message triggers | not testable yet: needs Init (subscriptions); after the migration to subscriptions! |
| Message triggers: EndCollection subscribes each trigger type; the message starts the trigger's effect | not testable yet: needs Init's spMS2 notifications |
| DeactivateUnusedVisualEffects: stopped effects held only by the manager go back to the free list | not testable yet: reads the effects' counts (the port's Rc counts); no tick in the facade reaches Update |
| KillOrphanedEffects: active effects held only by the manager get Stop(1) | not testable yet: same (counts) |
| Snow line: SetSnowlineState adds the height overlay 0x07f94207; UpdateSnowline by date and hemisphere | not testable yet: terrain view overlay manager has no fake |
| DoRenderPropertiesChanged: the effect detail (+0xce4) from the render properties, effects re-created | not testable yet: needs Init |
| Screen flash and lighting tint of light events | not testable yet: no draw context (SC4DrawContext) |

## Visual effects (cSC4VisualEffect)

| Behaviour | Test |
|---|---|
| Start: started on, stopping off; Stop(0) soft unless flag 2 (`-hardStop`), Stop(1)/(2) hard | M `stop_transitions_clear_started_or_set_stopping` |
| CheckEffectFlag tests the description's flags bitset (+0x40) | M `the_best_priority_under_the_detail_level_wins` |
| Start starts every component (slot 3) | M `an_effect_starts_its_particle_components` |
| Start posts the start message (+0x148..+0x150) with the effect as cIGZUnknown | not testable yet: +0x148 is set by SetDescription's start message only after Init's spMS2 |
| SetFinishNotifyMessage (+0x48, +0x4c) posted when a stopping effect finishes | not testable yet: finishing is seen by Update |
| SetModelFromOccupant: void param 7 to the components | not testable yet: needs an occupant with a model (cISC4Occupant fake with model) |
| SetFloatParams/SetVectorParams: index <= 19, count stored once | not testable yet (unit tests in visual_effect.rs) |

## Components

| Behaviour | Test |
|---|---|
| Particles: Init reads the terrain size (CellCount * CellWidth) | M `an_effect_starts_its_particle_components` (Init runs on a 64 x 64 terrain) |
| Particles: Start/Stop, emission rate, life, random walk, Update and ApplyEffect | not testable yet: Update needs a draw context |
| Model-based and geometry-sourced particles: SetDescription, Stop | not testable yet: need SL::spModelMaker / resource models |
| Dynamic particles: rigid bodies over the ATM | not testable yet: SL::ATM fake |
| Decals: Start/Stop/Update on the terrain view | not testable yet: terrain decal manager fake |
| Sound effects: Start posts the script's sound id to SL::spSS (0xea451903), Stop the stop event (0x6a451908); no sound system: silent | C `a_sound_effect_posts_its_sound_to_the_sound_system` |
| Camera effects: `-zoom n` zooms in (camera effects on, more than one step out), `-target` moves the view target | C `a_camera_effect_zooms_in_when_camera_effects_are_on`, `a_camera_target_effect_moves_the_view_target` |
| Camera `-rotation r` lands on the zoom byte (+0x20): the effect rotates to +0x21, always 0 (bug of the original, kept) | C `a_camera_effect_rotation_lands_on_the_zoom_byte` |
| Scrubber (demolish filter), sequence, attractor, brush effects: Start/Stop/ApplyEffect | not testable yet: each needs its SL service (demolition, occupant manager, terrain) faked |
| Effect maps: MapCount, MapVerts, AddRectToMap, heights | not testable yet: made by the manager's Init |

## Scripts and resources (cSC4EffectsParser, cSC4EffectsResource, cSC4EffectsResourceFactory)

| Behaviour | Test |
|---|---|
| ReadyToParse needs a manager; SetManager keeps its collection; `effect ... end` adds there; `-hardStop` is flag bit 2 | P `an_effect_block_lands_in_the_managers_collection` (B0329) |
| Priority outside 1..5 refused; the name stays, so later effects of the parse are "nested" | P `an_effect_priority_out_of_range_is_refused` |
| `setPriority name n [other]`: the remap gives the priority (no range check) and the new name | P `set_priority_remaps_a_later_effect` |
| `loadResource id`: the shipped resource through spRM, merged into the manager | R `the_shipped_effects_resource_loads_into_the_manager` (B0329) |
| The factory: CreateInstance by GZCOM 0x2a5118ad, SerialRead of the record's cIGZIStream, Read version 3/4 | R `the_shipped_effects_resource_loads_into_the_manager` (real data: 1154 effects) |
| Write: the sections at version 4 | unit test `write_sections_in_original_order` (effects_resource.rs) |
| Each `effect` switch sets its bit: viewRelative 0, noAutoStop 1, hardStop 2, rigid 3, noPropagate 4, applyCursor 5, ignoreOrientation 6, noLODStop 7, manualRestart 8 | P `each_effect_switch_sets_its_flag_bit` |
| `effectsResource id name` blocks with resource saving | not testable yet through the facade (its RM has no GetNewResource factory or writable segment); unit tests `effects_resource_command_tests` over an SL::spRM double |
| The particle, decal, shake, light, sequence blocks and their switches | not testable yet through the manager's interface (the descriptions have no getter but the collection's; candidates for the next pass) |
