# av-advisors: behaviours of the original

What the advisors, the advice, the advisor system, MySim and the tutorial do in the game, read from the
original (`tools/sc4ref.py src/dis`), and the test that pins it. Files: `F` behaviour_finance.rs, `S`
behaviour_safety.rs, `A` behaviour_advice.rs, `Y` behaviour_system.rs, `C` behaviour_city_advisors.rs,
`B` behaviour_advisor_base.rs, `V` behaviour_advisor_advices.rs (an advisor loaded with advices
through its real Read). "Not testable yet" says what the facade (av-testkit) lacks.

Most advice behaviour is split in two: the C++ advisors publish Lua globals and push events (testable here
through `FakeAdvisorSystem`), and the advice scripts in the game's Lua decide what to say. The script side
(triggers, texts, priorities from the tables) needs the advisor system's Init with a real Lua engine and the
game's scripts (see "Advisor system" below).

## Advisor base (cSC4Advisor, cSC4AdvisorBase)

| Behaviour | Test |
|---|---|
| CityPostInit (0x26d31ec1) runs the virtual update_variables | F `city_post_init_publishes_the_budget_as_lua_globals` |
| 0xc2c09554 posts the self-update 0xca8f3db6 with data1 2, data2 0 | B `the_refresh_message_posts_a_kind_2_self_update` |
| post_self_update is a post of 0xca8f3db6 with SetData1/SetData2 | F `building_changes_coalesce_into_one_self_update` |
| Simulate(1): month count +1, simulate_month = update_variables | F `simulate_month_rereads_the_budget` |
| Simulate(0): the day from spSimulator GetSimDate DayNumber, simulate_day (update_variables once while +0x141) | not testable yet: no IGZDate fake (cIGZDate is not `#[fakeable]`, FakeSimulator has no GetSimDate) |
| simulate_day: n/30+1 advices per day round robin (+0x9c), skip current (2) / disabled (64), fire when the day and month gates pass and GetTrigger is true; active advices time out (0x8000 sticky), stay while flag 256 or the trigger holds, re-text (16) and notify 0x8a09fa66 | not testable yet: GetTrigger is Lua (cSC4Advice::get_raw_trigger); advices come from Init (Lua tables) or Read (needs advice objects whose trigger a test controls) |
| simulate_day_events: each queued event activates the advices subscribed to it, with the event's subject | not testable yet: same (advices with triggers) |
| on_advice_activation / on_advice_deactivation: flags, times, sNotify 0x8a09fa64/65 with the advice | V `the_trigger_message_force_fires_an_advice`, `retiring_an_active_advice_deactivates_it` (found B0335, fixed); the command post 0x8a09fa6c needs GetCommandID, set only by Init (Lua) |
| DoMessage 0xea917750: flag 512 on every advice from data1, then the refresh | V `refresh_renotifies_the_current_advices` |
| DoMessage 0x8a917759 (refresh): sends 0x8a09fa67 with the advisor, re-notifies every active advice (SetFlags 2 off/on, 0x8a09fa64) | V `refresh_renotifies_the_current_advices` (found B0335, fixed) |
| DoMessage 0x4a91dd6e (AdvisorTrigger): force-fire the advice by GUID / title GUID / message GUID (0x600); the advisor's own ID fires all (0x400) and posts 0xea917750 | V `the_trigger_message_force_fires_an_advice` |
| DoMessage 0x4a92ecef (AdvisorPrint): the debug dump of one advice | not testable yet: needs advices; debug only |
| Base DoMessage 0x99ef1142/3: a building with property 0xea3209f8 posts post_self_update(1, key instance) | not testable yet: needs ISC4BuildingOccupant + BuildingDevelopmentSim GetBuildingKey and a bool property (facade has the pieces; not written) |
| Base DoMessage 0xca8f3db6 data1 1: the advice of GUID data2 re-tested unless civic flag 2; data1 2: advices with flag 4096 re-tested | not testable yet: needs advices |
| Base DoMessage 0xea8ae29a: reward advices (CLSID 0xaa371c32) re-tested | not testable yet: needs advices |
| Base Init subscribes 0x99ef1142/3, 0x26d31ec1, 0xea8ae29a, 0xc2c09554; Shutdown removes them | not testable yet: cSC4Advisor::Init reads `advisors[index]` from the scripting context first |
| Write: version 3, +0x28, names, four counters, advices (object, times, current, session), event queue | B `an_advisor_saves_its_names`, C `neighbour_deal_changes_queue_the_advisors_own_events` |
| Read: version 3 only; the names, counters, advices and events | B `an_advisor_saves_its_names` (names, version); V `read_restores_the_advices_and_the_current_ones` (advices, the active ones current) |
| load_heads / GetHeadAnimCount / SetHeadAnim / GetHeadAnimID | not testable yet: the heads come from Lua (`advisor_heads`) |
| PushEvent queues (id, subject); CommandWouldTrigger; RetireAdvice | PushEvent via C `neighbour_deal_changes_queue_the_advisors_own_events`; RetireAdvice V `retiring_an_active_advice_deactivates_it`; CommandWouldTrigger needs GetTrigger (Lua) |
| the interface lookup of every advisor, advice, subject, the advisor and tutorial systems: the original's IIDs | V `the_advisor_classes_answer_the_original_faces` |

## Finance advisor (cSC4AdvisorFinance)

| Behaviour | Test |
|---|---|
| update_variables: g_funds, monthly income/expense, the 12 tax rates in GetTaxRate order, tax income, borrowed, limit, bond payments, neighbour deal income/expense | F `city_post_init_publishes_the_budget_as_lua_globals` |
| Building changes coalesce into one self-update (+0x144), cleared by the self-update; other types ignored | F `building_changes_coalesce_into_one_self_update` |
| Init sets +0x141 (re-read on the first day) | not testable yet: Init needs Lua; the day path needs IGZDate |

## Safety advisor (cSC4AdvisorSafety: police, fire, health and education strikes, disasters)

| Behaviour | Test |
|---|---|
| Police / fire / transit / school / health strikes: the g_*_strike global and the event, with a subject holding the message's object when it begins | S `strikes_set_their_global_and_push_their_event` |
| Jailbreak start/end: g_jailbreak and events 0xca616650 / 0x6a61665a; nothing without the jail | S `a_jailbreak_needs_its_jail` |
| A fire disaster begins: in-progress, fire started, cause globals (2 arson, 5 flammability, 4 effects), the "begun" event (0xca1b1e64 ^ id) at the location, the general event 0xca3c0412 | S `a_fire_disaster_begins` |
| Cause 1/3/4 marks the disaster handled: event 0xcc3298dc ^ id, no general event, location alarms (0xea1f0dcd) silent until DisasterEnded | S `a_handled_fire_silences_the_alarm_until_disasters_end` |
| A riot begins and ends: riot_started / riot_ended | S `a_riot_begins_and_ends` |
| Any other disaster (not fire, not riot): pushed as handled (0xcc3298dc ^ id) and +0x14b set | S `any_other_disaster_is_pushed_as_handled` |
| Disasters end: the damage report from the layer's cost block (count unsigned, cost, dispatch effectiveness x100), fire_ended after a fire, event 0xaa31a2f7 | S `disasters_end_with_the_damage_report` |
| Coverage report 0xca8dcdb4: data2 >= 3 picks 0xca3fcef4 / 0xca3fcefa by data1; nothing without object | S `coverage_reports_need_three_strikes` |
| 0xaa667ce2 / 0xaa552f77: an event with the message's object | S `zoo_escapes_and_lost_plants_push_their_object` |
| Building changes coalesce; the self-update runs update_occupant_variables when a building changed | S `safety_building_changes_coalesce` (the coalescing; the walk not yet) |
| update_variables: crime, police, fire, health, education globals (criminal count, arrests, strike chances x100...) | not testable yet: needs fakes of the police, crime, fire, residential simulators with every getter it reads (writable, not written) |
| update_occupant_variables: station counts and coverage by walking the occupant manager | not testable yet: needs an occupant manager with civic buildings and their exemplar properties |
| Init / Shutdown subscriptions | not testable yet: Init needs Lua |

## Utility advisor (cSC4AdvisorUtility: power, water, garbage, neighbour deals)

| Behaviour | Test |
|---|---|
| Power strike on/off: g_power_strike and events 0xea31a30a / 0x2a31a30f | C `a_power_strike_sets_its_global_and_event` |
| Neighbour deal change kinds 3..6 queue the advisor's own event from the table with the deal as subject | C `neighbour_deal_changes_queue_the_advisors_own_events` |
| Buildings, networks and deal changes share one self-update (+0x144 bits 1, 2, 4) | C `networks_and_buildings_coalesce_into_one_update` |
| update_variables / update_occupant_variables / update_neighbor_deal_variables: power, water, garbage, deal globals | not testable yet: needs power/plumbing/garbage simulator and neighbour-deal fakes |
| simulate_day_events: deal events match only the advices of the deal's type (cSC4AdviceNeghborDeal GetDealType) | not testable yet: needs advices |

## Transport advisor (cSC4AdvisorTraffic)

| Behaviour | Test |
|---|---|
| Buildings and networks coalesce into one self-update | C `networks_and_buildings_coalesce_into_one_update` (found B0333, fixed) |
| Zotted cars: a set of objects (data1 1 add, 2 remove), g_car_zot_count its size | C `zotted_cars_are_counted_once` |
| Init subscribes 0x4c04de69 once, before the base Init | not testable yet: the base Init after it needs Lua |
| update_variables / update_occupant_variables: traffic, commute, transit globals | not testable yet: needs traffic simulator fakes with their getters |

## Health and education advisor (cSC4AdvisorHQ)

| Behaviour | Test |
|---|---|
| Buildings only coalesce into one self-update | C `the_hq_advisor_coalesces_buildings_only` |
| update_variables / update_occupant_variables: schools, hospitals, EQ, HQ globals | not testable yet: needs residential/civic simulator fakes and civic buildings |

## City planning advisor (cSC4AdvisorCityPlanning)

| Behaviour | Test |
|---|---|
| Building count, parks counted twice (both counters test group 0x1006), landmarks by key instance; a demolished landmark's entry stays at 0 (HasLandmark stays true) | C `city_planning_counts_parks_twice_and_keeps_demolished_landmarks` |
| Write: version 3, the base, counters, map size, pairs | C `city_planning_counts_parks_twice_and_keeps_demolished_landmarks` |
| Read of the same | C `city_planning_counts_parks_twice_and_keeps_demolished_landmarks` (read back, saved again equal) |
| update_variables: zones, demand, land value, pollution globals | not testable yet: needs zone, demand, land value, pollution simulator fakes |

## City situations (cSC4AdvisorCitySituations, cSC4CitySituationAdvice)

| Behaviour | Test |
|---|---|
| UpdateMySimAdvices / RetireAdvice | not testable yet: the situation advices come from the city situation manager (av-automata) and Lua |
| cSC4CitySituationAdvice Init / UpdateSituationFields / texts / progress | not testable yet: reads its Lua table |

## One piece of advice (cSC4Advice, cSC4RewardAdvice)

| Behaviour | Test |
|---|---|
| Created by GZCOM with the cISC4Advice IID 0x8a09f5f5 | A `an_advice_answers_the_iid_the_advisor_asks` (found B0332, fixed in av-api) |
| Constructor defaults: flags 16, priority 50, frequency 30, timeout 30, mood 3, increasing session IDs; the placeholder title is only a text key | A `a_new_advice_has_the_constructor_defaults` |
| CheckFlags (all bits), SetFlags set/clear; clearing 2 or a 0x200 mask marks the text (16) | A `advice_flags_set_clear_and_mark_the_text` |
| SetFlags(2) changes notify the global effect triggers (+0x178 / +0x180 of the effects) | not testable yet: the trigger list (+0x128) is filled by Init (Lua) or Read with triggers; needs a fake of the receiver |
| SetEventSubject marks the text | A `an_event_subject_marks_the_text` |
| Write/Read: version 4, nine sint32 in order, the triggers, the subject; Read sets 16 | A `an_advice_saves_and_loads_its_fields` |
| Init(int): reads the advice table (trigger, texts, priority, mood, frequency, timeout, flags, event and command IDs) | not testable yet: Lua |
| GetTrigger / get_raw_trigger: the Lua condition | not testable yet: Lua |
| refresh_text: the title/message tokens through the detokenizer | not testable yet: needs the string detokenizer and the LTEXT resources |
| cSC4RewardAdvice::GetTrigger: the reward's condition and the unlocked building | not testable yet: Lua (`advices[...]`) and BuildingDevelopmentSim |

## Advice subject (cSC4AdviceSubject)

| Behaviour | Test |
|---|---|
| Location clamped to [0, CellCountX/Z] (in cells); getters 0 without a location | A `a_subject_location_is_clamped_to_the_city_cells` |
| Clone copies location, object, data1, data2 | A `a_subject_clones_its_fields` |
| Write/Read: version 4, has-location, x z only when set, data1, data2, object; another version refused | A `a_subject_saves_its_location_only_when_set` |

## Advisor system (cSC4AdvisorSystem)

| Behaviour | Test |
|---|---|
| AddAdvisor files by GetID (same ID replaces), posts 0x8a09fa6a with the advisor; null accepted | Y `advisors_are_filed_by_id_and_announced` |
| GetAdvisor by ID, null when absent | Y `advisors_are_filed_by_id_and_announced` |
| RemoveAdvisor: false when absent; sends 0x8a09fa69, drops its event subscriptions, erases | Y `removing_an_advisor_is_announced_first` (the subscriptions not yet) |
| Context advice stack: Push / Get / Pop | Y `the_context_advice_is_a_stack` |
| GetAdvicePopupPriorityThreshold by difficulty (2 high, 1 medium, else low) | not testable yet: the thresholds are set only by init_advice_popup_priority_thresholds (Lua `tuning_constants`) |
| init_advice_popup_priority_thresholds: 100 x3, then ADVICE_POPUP_PRIORITIES_BY_SKILL_LEVEL low/medium/high | not testable yet: Lua |
| Init: scripting context, gc tags, detokenizer, reload_data (scripts from the .dat and the plugins), cheats, load_advisors, update_advisors, thresholds, subscriptions 0x26d31ec1 / 0x26d31ec4 / 0xca549ef2, the advisor window | not testable yet: needs a real Lua engine in SL::spLua (the facade has none; av-lua's engine is a concrete struct), spSC4's directories and the game's scripts |
| load_advisors / load_advisor: one advisor per `advisors` row, created by class_id, Init(index), RemoveAdvisor on failure, else 0x8a09fa6a | not testable yet: Lua |
| SetGlobalValue / SetLocalValue / PushEvent / Subscribe / Unsubscribe on the Lua state and the event map | not testable yet: Lua (the advisors' side is pinned through FakeAdvisorSystem) |
| simulate_all_advisors / tick_self / DoMessage (sim day/month → Simulate of each advisor) | not testable yet: needs Init's subscriptions |
| DoLink: "advisor:" / "advice:" links of the advice window | not testable yet: needs advisors with advices |
| Write/Read | not covered yet |

## MySim, dispatch, street sim, agent simulator, tutorial

| Behaviour | Test |
|---|---|
| cSC4MySim Init / InitFromTuning / UpdateVariables (mood, happiness from the city) / balloons / DoMessage / Read | not testable yet: tuning exemplars and Lua (`mysim` tables), the automata manager |
| cSC4MySimDispatch: move in, commute, switchTravel, path legs, Read | not testable yet: needs the automata and traffic network map fakes |
| cSC4MyStreetSim: attach to an automaton, trip variables | not testable yet: needs automata fakes |
| cSC4MySimAgentSimulator Init / DoMessage | not testable yet: needs the MySim pool and automata |
| cSC4TutorialSystem start/endTutorial (UI win proc, registry SetActive) and DoMessage | not testable yet: needs spSC4's tutorial registry and the UI |
| News ticker / city opinion | not in this crate (av-ui) |

Covered: 85 behaviours, 48 with a test (partial ones say what is left), 37 not testable yet or not covered yet; 37 tests.
