# av-disasters: behaviours of the original

What each disaster class does in the game, read from the original (`tools/sc4ref.py src/dis`), and
the test that pins it. Files: `L` behaviour_layer.rs, `F` behaviour_fire.rs, `M` behaviour_managers.rs,
`TV` behaviour_toxic_volcano.rs, `E` behaviour_earthquake.rs, `C` contract.rs, `CM` contract_messages.rs. "Not testable yet"
says what the facade (av-testkit) lacks.

## Layer (cSC4DisasterLayer)

| Behaviour | Test |
|---|---|
| Disaster switch nests (+0x68 counter, floored at 0); enabled only at 0 | L `the_disaster_switch_nests_and_floors_at_zero` |
| Init makes the 7 dlist managers through GZCOM and Inits them | C `layer_init_makes_the_dlist_managers_through_gzcom` |
| First begun disaster pauses, subscribes the 5 damage messages, posts 0xca1b1e64; last ended resumes, unsubscribes, posts 0xaa1b2002 | C `damage_assessment_spans_the_overlapping_disasters` |
| 0xca1b1e64 carries the instance as cIGZUnknown | C `disaster_begun_carries_the_instance_as_igzunknown` |
| Saving off while any disaster runs (DisableSave first, EnableSave last) | L `saving_is_off_while_any_disaster_runs` |
| Locations kept in order; by index; unregistered per instance (all for null) | L `disaster_locations_are_kept_per_instance` |
| Most recent location re-resolved through the instance's GetLocation | L `most_recent_location_follows_the_instance` |
| Resolve through a located occupant (FindOccupant, position, PositionToCell) | covered by F `starting_a_fire_at_a_cell_sets_its_building_on_fire` (DisasterHasBegun resolves the fire's building) |
| "Go to next disaster": newest first, one back per press, wrapping; camera on the cell centre | L `go_to_next_disaster_walks_back_from_the_newest` |
| GoToNextDisaster zooms in when the location asks for more zoom | not testable yet: cSC4CameraControl+0x110 has no getter (documented divergence in disaster_layer.rs `camera_zoom`) |
| Removed occupants add their damage cost during a disaster; network tile without cost = 10; not established: nothing | L `removed_occupants_add_their_damage_cost_during_a_disaster` |
| Damage tally per building flag (+0x2c & 1/2/4/0x20) and special-building list (& 0x1800400) | not testable yet: BuildingProfile+0x2c missing in av-iface (documented divergence `building_profile_flags`) |
| Dispatch timers: 0xe94671ec starts, 0xe94671eb/ed and 0x894671f6 stop; effectiveness = sum / (count * total) | not testable yet: cRZTimer is the wall clock (unit test `do_message_routes_the_dispatch_types` in the crate) |
| the interface lookup faces and Release | C `disaster_layer_faces_and_release` |

## Managers (cSC4DisasterManager and subclasses)

| Behaviour | Test |
|---|---|
| Random AttemptDisasterStart of fire, earthquake, toxic, riot, effect answers 0, makes nothing | M `random_starts_create_nothing` |
| Instance list: an instance once, removal true once | C `earthquake_manager_lists_an_instance_once` |
| Active instance count = instances in phase 1 | M `active_instances_are_those_in_phase_1` |
| Add/remove deferred to temp lists while processing (+0x40) | not testable yet: +0x40 is set by no reachable path (no caller sets it in the binary's managers) |
| One earthquake / one volcano at a time | M `earthquakes_and_volcanoes_run_one_at_a_time` |
| Riots capped at snRiotMaxInstances (3) active | M `riots_are_capped_at_three` |
| Riot tuning (0xcadb6b3e max instances, 0x2adb6b6d max leaders) from exemplar 0x4a38206d | not testable yet: no exemplar resource factory in the facade |
| Pipe burst needs a watered pipe at the cell | M `a_pipe_burst_needs_a_watered_pipe` |
| Volcano random start at a random cell | not testable yet: cRZRandom(-1) is time-seeded |
| Pipe burst random start spirals from a random cell to the first watered pipe | not testable yet: time-seeded cRZRandom(-1), and no cSC4PipeOccupant fake |
| Manager faces | `contract_faces.rs` |

## Fire (cSC4DisasterManagerFire, cSC4DisasterInstanceFire, cSC4FireOccupant, cSC4Flame)

| Behaviour | Test |
|---|---|
| One fire instance per city, Init once, listed in the manager, view subscriptions | F `the_fire_manager_keeps_one_instance` |
| Start fire at a cell: IgniteCell(x, z, false, false, 0) | F `starting_a_fire_at_a_cell_sets_its_building_on_fire` |
| Ignite: fire occupant inserted, target on fire + removal flag 2, fire automata for buildings, 0x49e3db1d, location per new family, aura effect | F `starting_a_fire_at_a_cell_sets_its_building_on_fire` |
| First fire: DisasterHasBegun, ATM 192, phase 1 (0xa9c7cab6), severity 1 (0x49d15b72) | F `starting_a_fire_at_a_cell_sets_its_building_on_fire` |
| Only flammable building/flora/prop burn; paused (not emergency) blocks unforced fires; burning: unforced 0, forced counter + 1 | F `only_flammable_buildings_flora_and_props_catch_fire` |
| Forced fire starts at threshold 0 (halved for max stage < 2); max stage from 0x49beda31 (default 2) | F `a_forced_fire_starts_at_the_first_stage_threshold` |
| Fire protection blocks unforced ignition (curve +0x108 rounds to >= 1) | not testable yet: the curves come from the tuning exemplar (no exemplar resource factory) |
| Update: UpdateAllFires on a 1000 ms clock; counts 0x49d15b73 {non-flora, flora} then zeroed | F `an_unprotected_fire_grows_by_one_per_update` |
| UpdateFire: unprotected unhosed counter + 1; protected/hosed `-RandomUint32Uniform(v26 + 1)` | F `an_unprotected_fire_grows_by_one_per_update` (the +1 branch); the random branch not testable yet (time-seeded RNG, curves) |
| UpdateFire: stage = first threshold above the counter; at max stage burn down (not in a tutorial); lot condition 5/6 near the top | not testable yet: needs 20 updates of the wall-clock 1 s timer |
| Spread: 1/chance[stage] roll, Gaussian cell around the box grown by radius + wind, IgniteCell with chance | not testable yet: time-seeded RNG |
| IgniteCell with chance: RandomDoubleRangeUniform(0, 100) above the flammability curve fails | not testable yet: the curve needs the tuning exemplar |
| Hosing: counter - amount, at or below 0 and ExtinguishFire; always true | F `hosing_a_cell_lowers_its_fires` |
| Extinguished fire dies when its random 0..4 s delay passes | not testable yet: wall-clock timer |
| Fire whose target left the city (flag 1) is killed: 0x49e3db1d {fire, 0}, location unregistered, RemoveOccupant | F `the_last_fire_dying_ends_the_disaster` |
| KillFire hands the location to another fire of the family | not testable yet: needs two fires of one family where the first dies (same wall-clock limit) |
| Last fire gone: severity 0, phase 3, DisasterHasEnded, history 0x49d15b74 += 1, ATM removed | F `the_last_fire_dying_ends_the_disaster` |
| Quick burn: toast list, at most 5 per update; ToastOccupant effects, flora killed, building without lot removed | F `a_quick_burn_destroys_the_cell_at_the_next_update` |
| ToastOccupant on a lot: DemolishRegion, radiation | not testable yet: no ISC4Lot fake with a bounding rect in the facade |
| Radius ignition: inner toasted, ring ignited with one family | F `a_radius_ignition_burns_the_core_and_lights_the_ring` |
| SetStage creates flames (model points or box) and updates them per stage | not testable yet: stage changes need several 1 s updates (frozen-fixture unit tests in fire_occupant.rs) |
| View messages: 0xa6b79602 ViewUpdate, 0x06cdb65b visibility by view level | not testable yet: the flames are not observable through an interface |
| Fire occupant save/load | not testable yet: needs a memory stream in the facade (`w.load` proposal) |

## Toxic (cSC4DisasterManagerToxic, cSC4DisasterInstanceToxic, cSC4ToxicOccupant)

| Behaviour | Test |
|---|---|
| Counting with no instance answers 0 and starts nothing | TV `counting_toxic_waste_starts_nothing` |
| Spill: one instance (Init: list, ATM 255, DisasterHasBegun); toxic occupant with "toxic_disaster_fx" on the cell; location registered; same cell adds | TV `a_toxic_spill_begins_a_disaster_on_its_cell` |
| Count in a cell rect, edges included | TV `a_toxic_spill_begins_a_disaster_on_its_cell` |
| ToxicSpill command (0x0bfb41ba) spills (x, z, amount) from its parameters | not testable yet: the facade cannot build a command-dispatcher message with parameters |
| Decay once a second: -1, hosed -4*hosed; at 0 removed; empty: Shutdown (DisasterHasEnded) | not testable yet: wall-clock timer, and SetHosed is not on an interface |

## Volcano (cSC4DisasterManagerVolcano, cSC4DisasterInstanceVolcano)

| Behaviour | Test |
|---|---|
| Start at a point: SetLocation, Init (ATM 192, DisasterHasBegun), SetState(3): "volcano_control" effect; phase table {0,2,1,1,3} | TV `a_volcano_starts_rumbling_at_its_point` |
| SetState of the same state answers 0 | TV `a_volcano_starts_rumbling_at_its_point` |
| No lava: state 7 -> 8 -> EndDeformation and Shutdown, disaster ends | TV `a_volcano_without_lava_ends_from_state_7` |
| Effect end 0xca493c1d matches the low 32 bits of `this` (x86_64 never-match bug fixed, 32-bit behaviour restored) | TV `the_control_effect_end_matches_the_low_32_bits` |
| Lava: InitializeVolcanoLava, production/solidification curves per tick, ends after mfTotalLavaTimeInSecs | not testable yet: lava needs the tuning exemplar and cSTEVolcanoLava (terrain) |

## Earthquake (cSC4DisasterManagerEarthquake, cSC4DisasterInstanceEarthquake)

| Behaviour | Test |
|---|---|
| Start: Init clamps the epicentre to the city, ATM 192, "QuakeStart", location of its cell, DisasterHasBegun; then state 2 and StartDeformation ("Quaker" x2, long terrain operation); GetPhase 1 | E `an_earthquake_starts_on_the_map_and_shakes_at_once` (file behaviour_earthquake.rs) |
| Fault line: typical slope plus random variation, Bezier control points | not testable yet: time-seeded cRZRandom(-1) |
| Ticks: state 1 grows the intensity, 2 deforms along the fault line (brushes 0x11/0x12), 3 waits 3 s, 4 EndEarthquakeAction (DisasterHasEnded, removed) | not testable yet: the deformation needs ISTETerrain brush fakes and the random fault line |
| Automata repulsors along the fault line | not testable yet: needs an automata controller manager fake with repulsors |

## Riot (cSC4DisasterManagerRiot, cSC4DisasterInstanceRiot)

| Behaviour | Test |
|---|---|
| New riot: Init, AddRiotLeader at the nearest road where the police curve is <= 1 and leaders < snRiotMaxLeaders | not testable yet: needs a traffic network, police grid and automata manager (rioter automata) fakes |
| Phase: leaders appear: phase 1, DisasterHasBegun, history; none left: phase 3, DisasterHasEnded | not testable yet: same |
| Update spreads, marks network occupants, crowd effects | not testable yet: same |
| Riot save/load | not testable yet: needs a memory stream in the facade |

## Pipe burst (cSC4DisasterInstancePipeBurst)

| Behaviour | Test |
|---|---|
| Init on a pipe, BurstPipe ("pipe_explodes"), leaks in wait, sinkholes, stop leak at cell, occupant inserted/removed, view level | not testable yet: cSC4PipeOccupant is a concrete class (the interface lookup 0x49c0c19f) the facade cannot fake |

## Effects and tools

| Behaviour | Test |
|---|---|
| Disaster effect follows 0x2a7b582e and ends on 0x2a7b582d | CM `disaster_effect_follows_its_location_and_ends_on_its_finish_message` |
| AttractDisasterEffect steers the first instance; CancelAttract | CM `effect_manager_steers_its_first_instance` |
| Last Release of a started instance shuts it down | CM `the_last_release_of_a_started_instance_shuts_it_down` |
| Torch tool: mouse down picks the terrain, IgniteCell(x, z, false, true, 0) and SetCause(1), audio messages, cursor | not testable yet: view input controls are made with `new` by the UI, not through CLASSES |
| UFO / effect disaster tool (cSC4ViewInputControlEffectDisaster) | not testable yet: same |

## Coverage

Rows: 72. Covered by a test: 41 (26 behaviour tests in behaviour_*.rs, the rest by the contract
tests); a row only partly covered counts as not covered. Every behaviour test was broken once in the
port (target-local mutation run) and failed with its `original!` fact. The rest are listed above
with what the facade lacks; the main gaps are the wall-clock cRZTimer (fire growth over seconds,
toxic decay, extinguish delay), the time-seeded cRZRandom(-1) (spread, fault line, random starts),
the tuning exemplars (no exemplar resource factory: response curves, lava, riot tuning) and
classes the facade cannot make (view input controls, pipe occupants, riot automata, terrain
deformation).
