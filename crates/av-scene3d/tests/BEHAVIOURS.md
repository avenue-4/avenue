# av-scene3d: behaviours of the original

What the S3DLib classes do in the game, read from the original (`tools/sc4ref.py src/dis/addr`),
and the test that pins it. Files: `M` behaviour_model.rs, `T` behaviour_texture.rs (facade tests
over the game's .dat files), `G` tests/geometry.rs (pure tests on models built in memory), `F`
tests/typed_faces.rs, `U` a unit test in src. "Not testable yet" says what the facade (av-testkit)
lacks; "no test" marks a row whose fixture test of the original was removed with the old harness.

## S3D models (cS3DResModelFactory, cS3DResModel)

| Behaviour | Test |
|---|---|
| SerialRead: 3DMD/HEAD version gate, VERT (groups, format, stride, box), INDX, PRIM, MATS, ANIM (frame tables, out-of-range meshes dropped), PROP (sorted), REGP | M `a_vehicle_model_loads_with_its_frames_and_meshes`; G `a_model_record_reads_its_groups_frames_and_boxes`, `foreign_types_magics_versions_and_cut_records_are_refused`, `a_mesh_pointing_past_the_vertex_groups_is_dropped` |
| The vertex-group box: first vertex, then maxss/minss | M `a_vehicle_model_loads_with_its_frames_and_meshes` |
| GetModelBounds: union over every frame and mesh | M `model_bounds_cover_every_frame`; G `model_bounds_are_the_union_over_every_frame` |
| GetModelFrame: texture by ID, by the model's group, then the fallback 0x07F94200 (ID cleared) | M `a_frame_binds_its_textures_in_the_originals_order` |
| GetModelFrame copies the frame's meshes and materials; a frame past the end fails | M `frame_changes_keep_the_resource_arrays_alive` |
| GetModelInstance / GetModelInstance(animated): a failed frame releases the instance | M `an_instance_needs_a_frame_and_takes_the_models_bounds` |
| the interface lookup: cIGZPersistResource and cIS3DResModel only | F `res_model_answers_persist_resource_and_model_but_not_unknown` |
| GetMeshAndMaterial | no test |
| LOD: the model maker picks a model per zoom (S3D instances per zoom/rotation) | not in this crate: the LOD choice is the model maker's |

## Model instances (cS3DModelInstance, cS3DModelInstanceAnimated, cS3DMeshAndMaterial)

| Behaviour | Test |
|---|---|
| GetBounds is the resource's GetModelBounds, cached | M `an_instance_needs_a_frame_and_takes_the_models_bounds` |
| GetWorldBounds and GetSortValue | no test |
| Constructor defaults (properties 2, frame 1.0s) and SetModelResource | no test |
| SetFrame loads a new frame (2), a frame past the end is 0 | M `frame_changes_keep_the_resource_arrays_alive` |
| Mesh(i) slots own one reference per array (cRZAutoRefCount); the resource's arrays outlive every instance (B0304) | M `frame_changes_keep_the_resource_arrays_alive`; U `res_com::mesh_slot_tests::*` |
| IncrementFrame, frame sets and play modes | no test |
| DoAutoFrameUpdate / SetAutoFrameRate (rate * 0.001) | not testable yet: no clock in the facade drives it; a unit test only |
| SetOpacity, SetHighlight, SetSelfIlluminated (draw attributes) | not testable yet: their effect shows only in the draw context (SC4DrawContext not in the facade) |
| Faces of the instance classes in the original's order | F `model_instance_faces`, `animated_model_instance_faces`, `mesh_and_material_faces` |

## Model processor (cS3DModelProcessor)

| Behaviour | Test |
|---|---|
| SetModel refuses an animated instance of 2 frames or more | M `the_processor_converts_a_copy_and_gives_the_resource_back`; F `set_model_refuses_an_animated_model_with_two_frames_or_more` |
| SetModel converts each format-2 mesh to a 24-byte copy (position, 0xFFFFFFFF, uv); the destructor gives the resource's arrays back | M `the_processor_converts_a_copy_and_gives_the_resource_back` |
| SetModel refuses another vertex format or no meshes | F `set_model_refuses_a_mesh_in_another_vertex_format`, `set_model_refuses_an_instance_without_meshes` |
| CreateVertexNormals | G `vertex_normals_are_the_area_weighted_mean_of_their_faces`, `triangle_double_area_normal_is_twice_the_area_along_the_normal` |
| SortMeshes (stable reverse order of equal keys, NaN) | no test |
| LightModel: the lighting manager's colours into the converted vertices | not testable yet: no cISC4LightingManager fake in av-testkit |
| Deform (DeformModel of the model-based effects) | not testable yet: the deform is the caller's (av-effects), on the processor's copy |

## Textures (cS3DFSHTextureFactory, cS3DShapeFile, cS3DTextureBindingFactory)

| Behaviour | Test |
|---|---|
| FSH SerialRead: frames, size, mip chain, format of the first entry; only type 0x7AB50E44 | T `a_shipped_texture_reads_its_size_and_mip_chain` |
| OpenInfoOnly fails on every path | T `a_shipped_texture_reads_its_size_and_mip_chain` |
| GetBinding(key): the key map first, else GetResource + Get/CreateNewBinding + SetBindingImageData; one texture per key | T `a_texture_binding_is_created_once_per_key` |
| GetBinding(id): the key {0x7AB50E44, 0x1ABE787D, id} | T `a_texture_binding_is_created_once_per_key` |
| Release / FreeBinding / free pool / FlushAll / AdjustFreePoolSize | no test |
| FindBindingParams (LOD offset, bit depth), GetBindingInfo | no test |
| GetStatsString text | no test |
| DoMessage (reload textures) re-binds every keyed binding | not testable yet: needs the bus subscription of Init ( looks up its services itself) |
| Faces in the original's order | F `texture_binding_factory_faces_in_the_original_order`, `texture_resource_faces` |

## Materials, sprites, camera, helpers

| Behaviour | Test |
|---|---|
| cS3DMaterialManager::CreateMaterial | no test |
| cS3DResSpriteAnimFactory::SerialRead (anims and tables) | no test |
| cAnimatedSpriteTableData::Init | no test |
| cS3DCamera (every method) | no test |
| cS3DMeshBuilder, cS3DTriangleIterator, nS3D math and texture utilities | G `triangle_double_area_normal_is_twice_the_area_along_the_normal` (TriangleDoubleAreaNormal only) |
| cSC4PackedRenderState::PackRenderState | no test |

Covered: 21 of 40 behaviours.
