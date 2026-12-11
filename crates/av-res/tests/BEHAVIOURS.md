# av-res: behaviours of the original

What the SC4Res classes do in the game, read from the original (`tools/sc4ref.py src/dis/addr`),
and the test that pins it. Files: `E` behaviour_exemplar.rs, `C` behaviour_command_parser.rs (both
facade tests over SimCity_1.dat or the original's fixture lines), `O` an existing
fixture-compared test (`tests/oracle_*.rs`, runs without the original). "Not testable yet"
says what the facade (av-testkit) lacks. cSCResExemplar and its factory live in av-lib; they are
listed here because the cohort, the cache and the views of this crate are built on them.

## Exemplars and cohorts (cSCResExemplar, cSCResExemplarCohort and their factories)

| Behaviour | Test |
|---|---|
| Binary exemplar read: header, cohort key through SL::spRM and SetCohort, count, per property ID + kind byte + GetFieldVariant | E `every_shipped_exemplar_and_cohort_loads` |
| Own property over the cohort's, cohort's over its parent's | E `a_building_exemplar_inherits_through_its_cohort_chain` |
| A cohort answers its parent's properties; IsPropertyLocal only its own | E `a_cohort_answers_its_parents_properties` |
| Exemplar IsPropertyLocal (own vector) vs HasProperty (cached map) | E `is_property_local_sees_only_the_exemplars_own` |
| GetPropertyList: the cached map through Push_Front (reverse ID order) | E `the_property_list_is_the_merged_map_reversed` |
| List elements answer the interface lookup (cISCProperty) | E `property_list_elements_answer_the_property_face` (ignored, B0331) |
| RemoveProperty uncovers the cohort's value, else erases | E `removing_an_own_property_uncovers_the_cohorts` |
| A missing cohort fails the exemplar read | E `an_exemplar_with_a_missing_cohort_fails_to_load` |
| CreateInstance makes only its own type (0x6534284a / 0x05342861) | E `each_factory_makes_only_its_type` |
| Typed AddProperty(id, u32) writes only the own vector (kept bug) | E `a_typed_add_property_writes_only_the_own_vector` |
| SetCohort/AddProperty with notify post 0xc53d10aa / 0x853d11f1 (group, instance) | E `changes_with_notify_post_the_change_messages` |
| Text exemplar/cohort (`EQZT`/`CQZT`): ParentCohort, PropCount, InterpretEntry | `res_exemplar_cohort_serial_t_sc4res_03::serial_read_text_properties` (port only); no shipped record is text |
| Cohort SerialRead/SerialWrite of the binary and text forms | O `res_exemplar_cohort_serial_t_sc4res_03::serial_read_write_match_original` |
| Resource-key properties (kind 1): the resource through spRM, a miss fails | not testable yet: no shipped exemplar has one; needs a synthetic record and a second factory |
| GetPropertyReadableName from the settings INI ("Properties") | not testable yet: no INI file in the facade |

## Exemplar cache (cSCExemplarCache)

| Behaviour | Test |
|---|---|
| processCohortChange re-sets the same cohort, which SetCohort ignores (kept bug) | E `a_cohort_change_does_not_regenerate_its_exemplars` |
| Init subscribes 0x853d11f1 and the segment message; Shutdown unsubscribes and empties | E `the_exemplar_cache_follows_the_bus` |
| exemplarPluginCallback: only exemplar and cohort types, keys not yet in the set | not testable yet: needs FindDBSegment(id) and a segment key list in the World's spRM |
| AddExemplar / RemoveExemplar / AddCohort / RemoveCohort and the change message | E `a_cohort_change_does_not_regenerate_its_exemplars` (Add*), E `the_exemplar_cache_follows_the_bus` (AddExemplar's posted 0x2537f799); Remove* in the unit tests (exemplar_cache.rs `tests_oracle`) |
| PerformQuery and the retained queries | not testable yet: needs a cISCExemplarCacheQueryDef fake in av-testkit |

## COM faces (the interface lookup of every class)

| Behaviour | Test |
|---|---|
| Key table, key enumerator, key filter, RGB customizer, cohort, exemplar cache, catalog views, key-table entry view and file parser answer the faces of their interface lookup | `contract_faces.rs` (7 tests, CLSID through `av_res::CLASSES`) |

## Command and file parsers (nSCRes)

| Behaviour | Test |
|---|---|
| SplitIntoArguments: whitespace, brackets, quotes, `#` comments, the kept bracket bug | C `a_script_line_splits_into_arguments`; O `oracle_command_parser_arguments::port_matches_oracle_fixture` |
| SubstituteVariables (`$x`, `${x}`, the parenthesised expression) | O `oracle_command_parser_arguments::port_matches_oracle_fixture` |
| Namespaces: SetVariable, Variable's outward lookup, Push/PopNamespace, `end` outside a block | C `namespaces_scope_the_script_variables` |
| PurgeNamespace by prefix | C `purge_namespace_erases_by_prefix` |
| define / enddef / create with %param substitution; redefinition | C `a_macro_expands_its_parameters` |
| Macro and argument errors (messages as the original's) | C `macro_errors_are_the_originals`; O `oracle_command_parser_builtin_commands::port_matches_oracle_fixture` |
| ParseExpression / ParseFloat / ParseInt and the value parsers | O `oracle_parse_values::port_matches_oracle_fixture` |
| cFileParser: NextToken, ParseEnum, StrToDEnglish, DToStrEnglish | O `oracle_file_parser::port_matches_oracle_fixture_18c` |

## Director and editor views

| Behaviour | Test |
|---|---|
| PreAppInit registers the exemplar and cohort factories with the resource manager | unit `res_lib_com_director::tests::res_lib_pre_app_init_branches` (World: no framework, no RM service, RM service) |
| OnStart adds the exemplar cache as a system service and the director as a hook | unit `res_lib_com_director::tests::res_lib_on_start_adds_the_cache_service_and_the_hook` (World with `av_res::CLASSES`) |
| Exemplar editor views (property view, resource catalog, key tables, curve and colour entry views) | O `oracle_property_view_helpers/b/c`, `oracle_resource_catalog_view_*`, `oracle_res_cat_base_view_*`, `oracle_standard_type_entry_views_get_value/b`, `oracle_happiness_curve`, `oracle_general_curve_display`; through the facade: not testable yet (no av-win window in it) |

## Readers that live in other crates

The FSH and S3D readers are av-scene3d's (crates/av-scene3d/tests/BEHAVIOURS.md). The LTEXT reader (cSLString::Load
through GetPrivateResource) is av-lib's; LotConfig and building exemplar parsing (cSC4LotConfiguration::Init
cSC4LotConfigurationManager::InitBuildingInformation) are av-sim's: they belong in
those crates' inventories.

Covered: 28 of 32 behaviours (the director's two through World-based unit tests; 17 facade tests in E and C, one more in E for the cache's bus, 7 contract tests of the faces).
