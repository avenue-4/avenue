# av-audio: behaviours of the original

What each SC4Audio class does in the game, read from the original (`tools/sc4ref.py src/dis`), and the
test that pins it. Files: `F` behaviour_filters.rs, `FI` behaviour_fire.rs, `S` behaviour_scape.rs, `A`
behaviour_ambience.rs, `D` behaviour_director.rs, `SM` behaviour_sound_manager.rs.
"Not testable yet" says what the facade (av-testkit) or the port lacks. The unit tests in src/ are
named where they are the only cover; "no test" marks a row whose fixture test of the original was
removed together with the original comparison harness.

## Ambience filters (SC4AudioAmbienceFilters.cpp, 76 classes)

| Behaviour | Test |
|---|---|
| Night / day follow SL::spLightingManager IsNight (Day = !Night) | F `day_and_night_follow_the_lighting_manager` |
| Zoom1..Zoom5 each answer one zoom (0..4) of SL::spViewUtilities +0x14 | F `each_zoom_filter_answers_for_one_zoom` |
| Surface / subway / pipe view answer GetCurrentViewLevel 1 / 2 / 3 | F `view_level_filters_follow_the_view` |
| Paused only for a player pause; Slow/Medium/Fast for GetSimSpeed 0/1/2 | F `sim_speed_filters_follow_the_simulator` |
| DrivingMode answers SL::spVehicleManager IsDrivingMode; Always is true | F `driving_mode_and_always` |
| Zone cell filters (residential 1..3, commercial 4..6) and the last-cell cache | F `zone_cell_filters_answer_and_cache_the_last_cell` |
| Road cell filter: ExistsNetworkOfType(x, z, 1), called twice on a miss | F `road_cell_filter_asks_for_network_type_one` |
| Other network cells (street 72, rail, subway, pipe, highway), water | no test |
| Crime / desirability / wealth / growth-stage cells by the simulators' grids | no test; not testable yet through the facade: FakeGrid answers no crime/land-value grid of the simulators |
| Occupant filters: building (QI 0x87dda3a9), traffic (group 0x4002 not 0x4005), landfill (type 0x6a11bd2b), emergency vehicle (groups 16898/16936/16913) | F `occupant_filters_classify_occupants` |
| Occupant filters by lot wealth (SL::spLotManager GetOccupantLot, wealth 1/2/3), on fire (property 0x69dbebe1), powered | no test; not testable yet: no lot manager fake in the facade |
| the interface lookup of each family (cell/handle/occupant face + cISC4AmbienceFilter); Init/Shutdown true | no test |

## Disaster fire handler (cSC4AudioEventHandlerDisasterFire)

| Behaviour | Test |
|---|---|
| Init subscribes 0x99ef1142, 0x99ef1143, 0x26d31ec1, takes the scape manager, creates "Fires" (radius 100) with three crackles by fire count (1..9, 10..49, 50+) | FI `init_creates_the_fires_layer_with_three_sounds` (B0327) |
| A burning occupant inserted enters the layer at its position; removed, it leaves; others ignored | FI `burning_occupants_enter_and_leave_the_fires_layer` (B0327) |
| City load walks the occupants with the handler as filter and inserts every fire | FI `city_load_inserts_the_fires_already_burning` (B0327) |
| Shutdown unsubscribes and releases the scape manager | FI `shutdown_unsubscribes` |

## Scape manager (cSC4AudioScapeManager)

| Behaviour | Test |
|---|---|
| Init takes cIGZSndSys and cIGZSndMgr, adds itself as the system service 0x49e50ba1 | S `init_registers_the_system_service` |
| A group plays the sound whose [min, max] holds its instance count (start + volume, stop on leaving) | S `a_group_plays_the_sound_of_its_instance_count` |
| Instances cluster into groups by the layer radius; the group centre is the mean (remove divides by the count before the decrement, an original bug) | no test |
| Group positions for the ambience layers (distributed, intersected with a rect) | no test |
| OnTick fades each channel volume 1/7 of the gap per tick (the whole gap within 6) | not testable yet: the facade has no clock for cRZTimer (`w.tick` runs the tick list, the elapsed time is the wall clock) |
| A layer created with flag 1 registers its own id as a sound (1..INT_MAX); InsertInstance on an unknown layer creates "nameless" (radius 50) | no test |

## Event handler (cSC4AudioEventHandler)

| Behaviour | Test |
|---|---|
| Radio station by message 0x2a3ad653; the city posts station 0 | not testable yet: the handler reaches cIGZRadio, cIGZSndSys and the windows through per-slot `HObj` adapters (no interface in av-api) and is not created by the game (sound.rs) |
| Modal windows mute the game; a click outside plays 0xaa62c9d5 | not testable yet (same) |
| Construction sites in the scape layers 0xaa62c82a / 0xea62c800 / 0xc9dc0a61 / 0x49e7b4b0 | not testable yet (same) |
| Dispatch sounds 0x09c66951 / 0x29d99e9e for data1 in the mask 99 | not testable yet (same) |
| The disaster torch sounds follow the cursor | not testable yet (same) |

## Ambience manager and layers (cSC4AudioAmbienceManager, cSC4AudioAmbienceLayer, cGroupLayer)

| Behaviour | Test |
|---|---|
| Init adds the system service, takes the scape manager and cIGZSndSys, registers the sound handler, subscribes 12 messages, creates the filter 0x4a401ba7 | A `init_takes_the_services_and_subscribes_the_twelve_messages` |
| Init is false without the scape manager or the sound system (no subscription) | A `init_fails_without_the_scape_manager_or_the_sound_system` |
| City init reads the tuning and creates the layers from the exemplar ids | not testable yet: needs the tuning exemplar 0x6a359c5c and the layer exemplars through Dat::Game (the facade test of this row is still to write) |
| Occupants that need tracking (filter 0x4a401ba7) get a sound instance; moved/removed follow | unit `occupant_messages_keep_the_qi_results_ref_counts_balanced` (the reference counts only) |
| Railway crossings play the occupant's 0xaa87817a sound | unit `rail_crossing_posts_the_crossing_sound` (the message has no sender in the original) |
| Automaton callbacks (event 9 moved, 12/13 with 16/20/30) move, play or stop the automaton's sound | no test; the callback reaches the manager through the automaton's AddCallback |
| The attention rect around the camera picks the cells the layers score | not testable yet: needs SFX::Listener and SL::spCity/spOccupantManager fakes with cell geometry |
| Each layer scores its cell and occupant filters, keeps the loops of the best scores and the freshness scores | no test; not testable yet through the facade (the layer statics need SL::spRM and the cIGZSndSys face) |
| Focus loss pauses every layer (stage 4), focus back resumes (stage 1) | A `focus_loss_pauses_every_layer_and_focus_back_resumes` |
| City pre-shutdown shuts the layers down and drops them; Shutdown unregisters the handler and unsubscribes | A `city_pre_shutdown_drops_the_layers_and_shutdown_unsubscribes` |
| cGroupLayer clusters positions and answers the intersected group positions | no test |

## Sound manager (cSC4AudioSoundManager), listener, emanation models

| Behaviour | Test |
|---|---|
| Init takes cIGZSndSys and cIGZSndMgr, registers the event handler and the 20 ms update target, subscribes 7 messages, takes the preferences' volume (0 with sound off) | SM `init_registers_with_the_sound_system_and_takes_the_preference_volume` (tuning from Dat::Game) |
| Init is false without cIGZSndMgr | SM `init_fails_without_the_sound_manager_service` |
| Shutdown stops every sound, panics the sound system, unsubscribes and unregisters | SM `shutdown_unregisters_and_unsubscribes` |
| A finished one-shot's completion removes it from the list, so focus regain does not replay it (needs the port's CPCMPlayer IsPlaying divergence) | SM `finished_one_shots_are_not_replayed_on_focus_regain` (real sound engine) |
| Pause, speed and listener moves update every sound; city pre-shutdown and app shutdown stop them; focus loss mutes | no test |
| cEaseSound eases position and volume toward the target | no test |
| The listener follows the camera: position, orientation, the zoom distances; posts 0x8a4a69c7 when it moved farther than the zoom's distance | unit `audio_listener::tests` (operator* only); not testable yet through the facade: the listener downcasts SL::spSS to the sound crate's cGZSndSys |
| Emanation models 2D/3D/3D-effects: volume and pan by distance and angle | no test; not testable yet through the facade: cSC4AudioSemManager::Init is not wired (needs HitMan's cHitSemService) |

## AEMS engine synth (cSC4AudioAEMSEventSystem, cSC4AudioAEMSSoundBank)

| Behaviour | Test |
|---|---|
| Load/unload a bank per vehicle exemplar; start/end the engine sound; velocity, throttle, wobble | not testable yet: the EA SND library is the `EaSnd` hook and the class has no test of these yet |
| The zoom (0xa6b79602) sets the engine volume from the zoom table | not testable yet: needs the `EaSnd` hook (UpdateVolume) |

## Jukebox and preferences (cSC4AudioPreferencesWinProc)

| Behaviour | Test |
|---|---|
| Playlists read from the exemplars per mode; missing files dropped; the exclusion list posted to the radio | no test |
| Slider value to volume by the tuner's min/max | no test |
| IsSongEnabled by the user's exclusion file | no test |
| The dialog's controls: sound and music on/off and volumes, the music list, done posts 0x231bbf91 | not testable yet: the win proc talks to its windows through `ComObj` slot adapters and `AudioPrefsEnv` |

## Audio COM director (cSC4AudioCOMDirector)

| Behaviour | Test |
|---|---|
| PreAppShutdown shuts down and drops the services PostAppInit stored (fire handler unsubscribed, scape manager out of the framework); true | D `pre_app_shutdown_shuts_the_services_down_and_clears_them` (B0336) |
| SFX::SoundManager / Listener / AmbienceManager answer the director's +0xb8 / +0xc0 / +0xa0 | D `sfx_accessors_answer_the_director_members` |
