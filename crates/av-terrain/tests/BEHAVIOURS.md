# av-terrain: behaviours of the original and their tests

Inventory read from the original (tools/sc4ref.py src/dis, the binary's data), not from the port.
Each row: what the behaviour changes, the original's address, and the test (file::name) or why
it is not testable yet. Tests run through `av-testkit` only, on the shipped data (Dat::Game).
Files: `H` behaviour_heights.rs, `S` behaviour_save.rs, `B` behaviour_brushes.rs,
`W` behaviour_water.rs, `L` behaviour_lifecycle.rs, `F` contract_faces.rs, `M` contract_messages.rs.

## cSTETerrain: life cycle, height map, sea

| Behaviour (what it changes) | Test |
|---|---|
| the interface lookup: the five faces | F::terrain_answers_its_five_faces |
| Init: grid from the city (cells + 1 vertices), sea = kSeaLevel, AddAgent(6, "cSTETerrain", 2) before the water's Init | H::a_new_city_is_flat_at_the_default_height_above_the_sea |
| Init: subscribes 10 messages (not 0x0c4a6af3); Shutdown removes 11 | L::the_terrain_subscribes_its_ten_messages_and_drops_them |
| Init: registers the 7 cheat commands on the command server | not testable yet (the facade has no cIGZCommandServer service) |
| Create: flat at kDefaultTerrainHeight, min/max = it, water reset (depth = sea - alt) | H::a_new_city_is_flat_at_the_default_height_above_the_sea |
| Create: region base height * kImageImportScaleFactor | not testable yet (needs an ISC4Region fake with GetBaseTerrainHeight; not written) |
| Create from a gray image / buffer, then erosion, edges, min/max | not testable yet (needs IGZGimexFactory and the erosion's recorded result) |
| Create: an obliterated city's segment is loaded instead | S::the_terrain_round_trips_through_an_obliterated_city |
| SetAltitude(i, h): wet keeps its level, dry floods only below the sea, else stale depth | H::set_altitude_keeps_the_water_level_and_floods_below_the_sea |
| SetAltitude(rect, h, redisplay): RecomputeWaterLevel + RedisplayTerrain | not testable yet (the redisplay half needs the view) |
| SetAltitudeAtVertex: Raise/LowerVertex by the difference | H::vertex_edits_clamp_to_the_terrain_height_limits |
| RaiseVertex / LowerVertex: clamps, depth = sea - alt, locked vertices stay | H::vertex_edits_clamp_to_the_terrain_height_limits, H::locked_vertices_ignore_every_edit |
| LockAltitude: flag 0x4000 over the inclusive rect | H::locked_vertices_ignore_every_edit |
| ChangeTerrainLevel: every vertex +/- amount | H::change_terrain_level_moves_every_vertex |
| GetDefaultTerrainRaiseLowerAmount = kTerrainRaiseLowerAmount (tuned 40) | H::change_terrain_level_moves_every_vertex (B0305, fixed) |
| SetSeaLevel: range [kMinSeaLevel, kMaxSeaLevel], water reset, posts 0x89171496 | H::the_sea_level_moves_only_inside_its_range |
| ChangeSeaLevel: +/- kSeaRaiseLowerAmount through SetSeaLevel | H::the_sea_level_moves_only_inside_its_range |
| GetAltitude(x, z): the triangle and plane interpolation, 0 outside | H::get_altitude_interpolates_on_the_cell_triangle |
| GetAltitudeAtNearestGrid | H::get_altitude_interpolates_on_the_cell_triangle |
| GetAltitudeAtVertex / GetAltitude(int) 0 outside; GetTerrainGridIndex | H::queries_outside_the_grid_answer_zero |
| IsLandVertex / IsWaterVertex / NumberOfWaterVertices(rect) | W::a_dug_hole_below_the_sea_holds_navigable_sea_water |
| GetLerpedWaterLevel, GetFaceNormal, GetLerpedNormal, GetSedimentValue | not testable yet (normals are filled by CalculateNormals from RedisplayTerrain, which needs the view; no fact recorded for the lerps) |
| RedisplayTerrain: min/max, normals, cliffs, textures, posts 0x278e3e03, 0x678e1c3a, 0x870bd618 | not testable yet (only with the view, +0x118; the view needs the renderer and the texture binding factory) |
| DoPostCityInit: creates the view, ripple, wave, overlay manager | not testable yet (needs SL::spViewUtilities, the renderer, the GL driver) |
| SetTerrainType: same type true, no post | W::the_terrain_posts_its_state_messages |
| SetTerrainType: new type posts 0xc922eb91, reassigns the textures | not testable yet (AssignSurfaceTexturesAndColors needs SL::spTextureBindingFactory) |
| SetWaterSurfaceDisplayState: posts 0x6ab97795 (Data1 = state) on a change | W::the_terrain_posts_its_state_messages |
| Begin/EndLongTerrainOperation: post 0xea3b0af1 / 0x6a3b0afd | W::the_terrain_posts_its_state_messages |
| SetTerrainCellFlags / GetTerrainCellFlags packing, changed result | W::cell_flags_round_trip_through_the_vertex_flags |
| HideTerrainCell / HideEven/OddTriangle / IsWholeCellHidden | W::cell_flags_round_trip_through_the_vertex_flags |
| IsPointHidden | not testable yet (no fact recorded beyond the cell flags; low value) |
| DoMessage: the 7 commands (Get/SetAltitude, GetCellAltitude, Get/SetSeaLevel, ApplyTerrainBrush) | not testable yet (needs a cIGZCommandMessage with a parameter set in the facade) |
| DoMessage 0x470bd214: DoErosion + redisplay | not testable yet (erosion's exact heights need a recorded run of the original) |
| DoMessage 0x2a612643: ReconcileEdgesWithNeighboringCities | not testable yet (needs the region's neighbour cities) |
| CreateFlatAreas, CreateShoreCliffs | not testable yet (need a recorded run; the cliffs need the view) |
| StartFlood / flood flow step | not testable yet (needs the animation tick manager and a recorded run) |
| UpdateWaveProducers / IsGoodWaveProducerLocation | not testable yet (needs the cSTEWaterWave from DoPostCityInit) |
| DoAnimationTick, volcanic ash regions | not testable yet (needs the view) |
| DoLighting, Start/StopAccumulatingTextureUpdates | not testable yet (lighting manager and textures) |

## Terraform brushes (cSTETerrain)

| Behaviour | Test |
|---|---|
| GetBrushExemplarID: the table false for type 7 | B::brush_types_map_to_their_exemplars |
| ReadBrushDescriptions from the exemplars of group 0x6a01fc2a | B::brush_costs_come_from_the_exemplar (and every brush test) |
| GetCostPerBrushApplication: cost vector at the level, 32 unknown | B::brush_costs_come_from_the_exemplar |
| BrushRadius: the largest component size at the level | B::brush_radius_and_ui_elements_come_from_the_exemplar |
| GetUIElementsForBrush: effects with defaults and the two values | B::brush_radius_and_ui_elements_come_from_the_exemplar |
| ApplyBrush: kEmptyRect, false for an unknown brush | B::an_unknown_brush_changes_nothing |
| ApplyBrushComponents + BrushFnRaiseLower (raise / lower brushes) | B::a_valley_brush_lowers_by_the_texel_times_the_strength |
| BrushFnSmoothen (smooth brush): moves earth, keeps the total | B::a_smoothing_brush_moves_earth_without_creating_it |
| BrushFnLevel (level brush): steps, lands exactly on the target | B::a_level_brush_lands_on_the_target_altitude |
| Exact heights of a textured brush stroke | not testable yet (the stroke's angle is a draw of sRand, seeded from the clock: needs a recorded run with a fixed seed) |
| BrushFnFlora, BrushFnPaint, BrushFnPlaceEffect | not testable yet (flora simulator, decals, effects manager fakes) |
| BrushFnLakeBed, Rain, CreateSpring, ApplyWaterErosionBrush | not testable yet (water simulation: needs a recorded run) |
| BrushFnVolcanoAsh | not testable yet (the flag 0x400 is only visible through the view's textures) |
| Begin/EndBrushScrub: brush sounds on SL::spSS | not testable yet (needs an IGZSndSys fake) |
| The terraform tools' charge per application | not in this crate |

## Save and load

| Behaviour | Test |
|---|---|
| Save: misc, altitudes, vertex flags, four edges (layouts, versions) | S::save_writes_the_original_records |
| SaveObliterated: flags &= 0x18 (live too), then Save | S::save_writes_the_original_records |
| Load: round trip bit for bit | S::the_terrain_round_trips_through_an_obliterated_city |
| Load: stops at the first missing record; old misc resets the type | S::load_stops_at_the_first_missing_record |
| Write / Read: version 2, the view, the stream's segment; > 2 refused | S::write_and_read_go_through_the_stream_segment |
| cSTETerrainView3D Write / Read: version 1 and the grid byte | S::the_terrain_view_saves_the_grid_switch |
| cSTESurfaceWater Write / SaveWaterInfo / LoadWaterInfo | not testable yet (no cIGZSerializable face; Write serializes the terrain object, which needs the COM serializer) |
| LoadEdgeAltitudes (the region's edge matching) | not testable yet (called only from ReconcileEdgesWithNeighboringCities) |

## cSTESurfaceWater and the bodies of water

| Behaviour | Test |
|---|---|
| the interface lookup: three faces | F::surface_water_answers_its_three_faces |
| Init: six subscriptions, AddAgent(4, ...), reset to sea level; Shutdown | M::surface_water_subscribes_its_six_messages_and_drops_them |
| GetWaterDepthAtVertex / GetWaterDepthForCell / HasDraftClearance | W::a_dug_hole_below_the_sea_holds_navigable_sea_water |
| GetWaterType: 0 land, 3 sea | W::a_dug_hole_below_the_sea_holds_navigable_sea_water |
| GetWaterType: 2 for water above the sea | not testable yet (needs water above the sea level, which only the flood/rain simulation makes) |
| 0x26d31ec4: UpdateBodiesOfWater numbers separate lakes 1, 2 | W::separate_lakes_are_separate_bodies_of_water |
| IsNavigable with a network passage or a power pole | not testable yet (needs network and pole occupant fakes) |
| UpdateNeighborConnections: water connections at the edges | not testable yet (needs a neighbours simulator fake) |
| 0x89d3e9f3 / 0x99ef1142/3 / daily: re-numbering after a bridge or a pole | not testable yet (occupant fakes) |
| AltitudeAtWhichFloodingWillOccur, UpdateFloodWaters, AnimateWater | not testable yet (needs a recorded run of the flood) |

## Terrain view, overlays, dialogs, effects

| Behaviour | Test |
|---|---|
| cSTETerrainView3D the interface lookup | F::terrain_view_answers_its_faces_and_its_own_clsid |
| cSTETerrainView3D Init, Draw*, LevelCell, DoMessage | not testable yet (renderer, GL driver, texture binding factory; the golden images of tools/sc4golden.py cover the drawing) |
| cSTEOverlayManager Add/RemoveOverlay, DrawOverlays, decals, shadows | not testable yet (texture bindings and the draw context) |
| cSTEChangeTerrainUI::DoDialog | not testable yet (av-win dialog resources) |
| cSTEEdgeReconcileInformMismatch dialog | not testable yet (av-win dialog resources) |
| cSTEVolcanoLava Init / DoMessage | not testable yet (effects manager, view) |
| cSTEWaterRipple Init | not testable yet (view) |
| cSTEWaterWave AddProducer, bound rect, mean orientation | not testable yet (no CLSID; created by DoPostCityInit) |

Coverage: 43 of the 79 rows of this crate are tested (54%; the terraform tools' charge is in
avenue). The rest need a renderer, a recorded run of the original (erosion, flood, a fixed sRand
seed), or fakes the facade does not have yet.

What the facade gained for these tests (av-testkit): `.dat_readers()` (binary exemplars and FSH
textures for SL::spRM), GetAvailableResourceList(+0x88/+0x90) and OpenDBRecord(+0x128) on the
World's SL::spRM, the `terrain_of` / `terrain_map_of` / `surface_water_of` slot setters with
`World::instance`, and `RamSegment` (a save file in memory with the cISC4DBSegment streams).
