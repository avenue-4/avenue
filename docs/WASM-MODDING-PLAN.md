# Let WebAssembly mods replace game systems in Avenue

Implementation plan for Mods · 2026-12-12 · First deliverable [#9](https://github.com/avenue-4/avenue/issues/9)

## Start here for implementation agents

**Build a trait-based SDK with replaceable algorithms.** The creator implements Rust behaviour. The
engine selects a provider at a safe boundary. The SDK keeps data near the algorithm and moves only
required changes. Keep native code in the host and original game. Every official mod must work with
native plugin loading disabled. A player installing a WASM mod needs no compiler.

The [provider contract](WASM-PROVIDER-CONTRACT.md) is part of this plan. Its decisions govern new
code. This file owns delivery order and acceptance. Existing behaviour is identified in the audit.
An unchecked item is work to implement. No new method, grant or manifest entry in these documents
should be advertised as available until it passes end-to-end verification.

| Question | Decision for the first implementation |
| --- | --- |
| What does a mod author write? | A [Rust trait implementation](WASM-PROVIDER-CONTRACT.md#a-concrete-rust-boundary) and a registration. The SDK handles bytes. Every graph lookup in the solver stays inside that guest. |
| How does the game call it? | One typed adapter per contract. Vanilla and WASM implement the same semantics. Use the existing ABI v2 and Wire, with generated typed wrappers. Preserve the direct vanilla path. |
| Who owns the city? | The host validates and commits. Only the selected provider chooses paths. Other mods can publish cost adjustments before the search or observe committed trips afterward. |
| Where is the graph? | A persistent provider instance caches a bounded projection. One initial load, changed pages and tombstones after edits, no topology transfer on unchanged requests. |
| How do mods interact? | **Replace** selects one owner. **Extend** adds systems and handlers. **Compose** connects ordered transforms and observers. Resolve conflicts before play. |
| What happens if a provider breaks? | Discard the unfinished source and pause required simulation work. Preserve the last commit. Only explicit delegation or predeclared out-of-scope trips use vanilla automatically. |
| How far do we go first? | Complete [#9](#first-delivery-for-issue-9) independently. Then demonstrate two interchangeable route solvers and a persistent station behaviour. Expand other domains after the proof. |
| What stays out? | No native pointer ABI, shared mutable city, per-cell host proxy, mandatory ECS rewrite, new network transport or removal of existing native support during migration. |

**First assignment for Opus.** Start with [0A](#assignment-packets). Record the current engine and guest
hashes, reproduce the first unsupported operation and capture vanilla and Community Fixes traces. Leave
the traffic algorithm untouched until that baseline exists. The first new behaviour to ship is #9.

**The practical test is a second mod.** Freeze the engine binary after the first extension ships.
Have a second author implement a different behaviour using only the public SDK. If it needs a new
engine switch, identify the missing fact, output or execution phase.

## Scope

Keep the Rust engine responsible for the clock, scheduling, world integrity, save codecs, rendering backend,
platform services and original algorithms. Give each replaceable algorithm a typed input and output. The
original implementation is the default. A guest may supply a different algorithm, add its own system or compose
with another mod. Use WASM for executable mod logic. Keep data packs, translations, models, audio and WGSL as
resources where appropriate.

This has a real limit. A mod can only affect state that the engine exposes. A new travel mode may require
making fixed-size engine tables extensible first. A different GPU backend, a new OS service or an incompatible
core save codec still needs host engineering. Never promise arbitrary binary patches through the API.

## Done when

Status on branch `feat/wasm-provider-api` (2026-12-12). Evidence is the named tests and release gates; numbers come from
real runs on the reference machine.

- [x] The three behaviours in #9 come from external packages. No engine branch selects an official mod, a fix
      ID, or an equivalent hardcoded preset. Unmodded and modded scenario outputs match their respective baselines.
      *(Community Fixes 0.1.0 publishes `PathPriorGroups` and the map style; dead per-mod switches removed; only the
      documented old-guest paths `from_legacy_mask` and `SetTransientCapRelief` remain. Scenario `diff` values 0 of
      16,269 changed, `regress` 183/183, official suites 14/14 with both the 0.0.1 and the current packages.)*
- [x] A real guest adds a persistent system and a building behaviour. Two independent guests can each replace
      route selection, in separate runs, without rebuilding Avenue. Two concurrent claims give a clear conflict.
      *(station queue and district heating; `crates/avenue/tests/route_proof.rs` with compiled time-min and
      transfer-min guests on one-way trips and round trips; both claimants refused, each naming the other.)*
- [x] A mod can combine traffic, economy, UI and its own saved data. Another mod can extend it through a
      versioned interface. Disabling either has tested consequences. *(`crates/av-mods/tests/combined_mod.rs`:
      transit-authority + student-discount over `transit.fares@1`.)*
- [x] An end-to-end test observes each advertised operation changing the game or returning a documented refusal.
      SDK declarations alone cannot mark a feature supported. *(`crates/avenue/tests/support_evidence.rs` is exhaustive
      over every Supported and Partial operation in `support.rs` and requires at least one named effect test for each;
      the pinned list of known gaps is empty. Evidence lives in the game, host and av-e2e tests listed in
      `support_evidence/{existing,p1,p2,p3}.rs`, including `mod_input_e2e`, `mod_ops_city_e2e` and
      `mod_app_commands_e2e`.)*
- [x] The official packages pass a WASM-only install, play, save and reload test. Large cities meet published
      budgets with real workloads. Vanilla replays remain bit-exact. *(`wasm_only_profile_e2e`; the measured envelope
      below passes on Big City Tutorial with default settings; av-bench 11/11 with unchanged checksums. Measured on
      macOS arm64 only: Windows and Linux runs are still to do.)*

## Reading guide

- Start an assignment with the [agent work order](#agent-work-order) and [backlog](#implementation-backlog).
- Check the [audit](#what-works-today), [binary protocol](#how-the-engine-talks-to-wasm) and [measurements](#measurements-and-their-limits).
- Review [technology choices and sources](WASM-PROVIDER-CONTRACT.md#2-technology-decisions-and-evidence),
  [binding](WASM-PROVIDER-CONTRACT.md#3-registration-versioning-and-ownership) and [state lifetime](WASM-PROVIDER-CONTRACT.md#4-data-ownership-and-lifetime).
- Use the [route contract](WASM-PROVIDER-CONTRACT.md#5-authoritative-traffic-execution), [failure matrix](WASM-PROVIDER-CONTRACT.md#failure-matrix)
  and [persistence rules](WASM-PROVIDER-CONTRACT.md#7-persistence-reload-and-diagnostics) as test specifications.

## What works today

The audit uses public [engine revision bec3f4979](https://github.com/avenue-4/avenue/tree/bec3f4979a2325d7796f93850fe6647f825c5483).
API 1.1 declares [73 hooks](../crates/mod-api/src/hooks.rs), [31 rule kinds](../crates/mod-api/src/rules.rs)
and [12 decision sites](../crates/mod-api/src/decide.rs). The runtime already has Wasmtime, ABI v2, capability
checks, queued commands, ordered decisions, rule snapshots, batched notices, worker jobs, attachments and
live reload. These are separate from the API line and the SDK package version.

| Package inspected | What the guest owns | Work to close the gap |
| --- | --- | --- |
| [Auto-Save](https://github.com/avenue-4/autosave/tree/8d6bc26) | Timing and notification policy | Preserve the host save operation. Test successful and failed saves through the real lifecycle. |
| [Community Fixes](https://github.com/avenue-4/community-fixes/tree/5ba6e40) | Rule values, decisions, hook logic and commands | Remove duplicated policy, wire missing calls and verify actual effects. Start with #9. |
| [Giant City](https://github.com/avenue-4/giant-city/tree/8375892) | Conversion, plan replay and size requests | Verify region button, job, founding, replay and reopen together. The city command adapter currently rejects `FoundCity`. Keep allocation bounds in the engine. |
| [Visual Clarity](https://github.com/avenue-4/visual-clarity/tree/ec2b5d6) | Settings and render hints | Filtering is a renderer facility. Exercise a package-owned sharpening shader using existing WGSL support. Compare pixels, pass count and GPU time with built-in CAS before retiring presets. |
| Local network add-on prototype, revision `83d8dd2` | Network rules, slopes and map inclusion | Test as an extra consumer. Its manifest requests Community Fixes `^0.1`, while the inspected release is `0.0.1`. Resolve versions before using it as a release gate. |

### Repairs with the highest leverage

1. **Connect declarations to execution.** [System binding](../crates/av-mods/src/runtime/systems.rs) supports
   additions, exclusive claims and conflicts. I found calls to `bind_systems` and `replaces` in tests, with no
   production binding to the simulator. [CityWorld](../crates/avenue/src/mod_world.rs) logs that it drops
   `Command::System` and returns success. Bind at boot before enable, check ownership at the real algorithm
   boundary and surface unsupported commands to the caller.
2. **Give objects WASM behaviour.** The [guest registrar](../crates/mod-api/src/guest.rs) discards all four
   `*_part` registrations. The [runtime](../crates/av-mods/src/runtime/parts.rs) stores native trait objects.
   Replace cross-boundary registration with a type filter, event mask and guest handler ID. Deliver typed batches
   for lots, buildings, networks and vehicles. Keep native Rust adapters for existing users during migration.
3. **Prove the last step.** The [city adapter](../crates/avenue/src/mod_world/domain.rs) explicitly rejects
   `SetTransientCapRelief` and `SetYearToDate`. Community Fixes constructs both in
   [demand](https://github.com/avenue-4/community-fixes/blob/5ba6e40/src/demand.rs) and
   [budget](https://github.com/avenue-4/community-fixes/blob/5ba6e40/src/budget.rs). Trace the triggers as well.
   I found guest decoding for `CityReady`, `BridgeFarAbutment` and `EdgeTable`, but no corresponding dispatch
   in `av-mods`. Cover each with an actual game action and an observable result.
4. **Protect the traffic worker.** A [TripGoalCost subscription](../crates/av-sim/src/traffic_simulator.rs)
   disables the background trip worker. [The edge-density adapter](../crates/av-sim/src/path_finder/mod_hooks.rs)
   can call the guest 16 times per queried car cell. [Replacement dispatch](../crates/av-mods/src/runtime/dispatch.rs)
   and [scalar decisions](../crates/av-mods/src/runtime/decide.rs) walk the load order even if one mod listens.
   Index ordered subscribers by hook and site. Rebuild on load, disable, scope change or reload.

## How the engine talks to WASM

The engine calls functions in the same process through Wasmtime. The [ABI](../crates/mod-api/src/abi.rs)
specifies **how to call**. The [Wire codec](../crates/mod-api/src/wire.rs) specifies **how to encode**
events, commands, queries and replies. No socket, HTTP, gRPC, JSON or BSON is involved in a normal simulation hook.

- The host writes little-endian fields without padding into a buffer in the guest's linear memory. Variable
  lengths use a `u32` prefix. In ABI v2 the [SDK inbox](../crates/mod-api/src/guest/abi_v2.rs) is 64 KiB.
  The [host](../crates/av-mods/src/wasm/instance.rs) uses the negotiated capacity, calls
  `mod_call2(hook_id, byte_count)` and receives a packed `u64` containing a guest offset and length.
  Zero means no answer. The result is borrowed until the next guest call. The input is copied.
- A 12-byte `EdgeDensityEvent` contains two 32-bit coordinates and four bytes for entry, exit, travel type and
  direction flag. A car moving west to east at (1, 2), one direction, encodes as
  `01 00 00 00 02 00 00 00 00 02 01 00`. The hook number is a separate argument.
- Scalar decisions use `avenue_decide(site, a0, a1, a2, a3, current)` and return an integer directly.
  [Guest imports](../crates/mod-api/src/guest.rs) include `host.view` and `host.view_read`, `host.view_into`
  and `host.command`. These can add crossings inside a hook. Some notices already travel in batches.
- ABI v1 guests and events exceeding the inbox use the allocation, call and free path. The manifest is TOML.
  The optional [settings description](../crates/mod-api/src/settings.rs) uses JSON for tooling.
- **Large inputs** — retain the current ABI. Issue a snapshot handle scoped to a phase and
  revision. Supply selected columns as bounded binary pages through a reusable buffer. Return indexed changes
  or paths in batches. Account for all copying. Never export a Rust pointer, struct layout or full city clone.
  Generate SDK codecs and golden byte fixtures from one schema. Keep RPC for separate processes if ever needed.

## Measurements and their limits

On an Apple M1 Max, macOS arm64, release profile, I built the two public host crates from the revision above
and compiled the four public packages from their pinned source revisions for `wasm32-unknown-unknown`.
I loaded them together with isolated settings, ran enable, city open and a tick against a minimal world,
and checked status and rules. All four ran with zero cuts and overruns in this smoke test. With both traffic
fixes enabled the merged rules contained `[5,10,5,10]` and `0x1be`. With just those two settings off both
entries disappeared. This verifies the runtime boundary. City simulation, rendering and save parity remain to test.

The existing [WASM benchmark](../crates/av-bench/src/workloads/wasm_mods.rs) uses five synthetic guests
listening mainly to lifecycle events. Its 50 µs median frame gate passed on the local release binary.
Its scalar benchmark also uses a Rust handler. It cannot predict the cost of replacing a simulator.

I adapted the benchmark's WAT guest and package loader to run identical minimal ABI v2 modules with unique
IDs in Play mode. Every handler returned zero for no answer. The probe asserted exact guest call counts,
running status, zero cuts and zero recorded overruns. Each tick row measures 10,000 individual `site::tick`
calls after 200 warmups. The cold group subscribed only to Month. Times include dispatch and runtime bookkeeping.

| Modules | Cold p50, µs/tick | All listen to Tick p50 | p95 | p99 |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 0.041 | 0.125 | 0.167 | 0.209 |
| 10 | 0.042 | 1.334 | 1.542 | 1.625 |
| 50 | 0.167 | 6.542 | 7.125 | 8.750 |
| 100 | 0.333 | 13.792 | 14.959 | 19.125 |
| 250 | 0.959 | 36.500 | 42.166 | 52.166 |
| 500 | 3.667 | 95.500 | 124.875 | 186.709 |

A second test timed 100 sweeps after one warmup. Each sweep called `site::edge_density` 65,536 times
(64 × 64 cells × 16 directions). Other loaded modules subscribed only to Month. The sweep directly exercises
dispatch without an intervening tick or budget settlement. Its no-listener control deliberately still calls
the site. The actual game can skip the loop entirely.

| Loaded | Edge listeners | Median ms/sweep | p95 | p99 |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 0 | 0.230 | 0.244 | 0.273 |
| 1 | 1 | 7.256 | 7.506 | 7.595 |
| 100 | 0 | 0.230 | 0.245 | 0.278 |
| 100 | 1 | 13.890 | 14.213 | 16.331 |

**Repeatability matters.** The tables show the first complete run with valid empty replies. Of five runs
of the final probe, two finished all checks. Three stopped at 250 Tick subscribers. In each of those, the
first offending guest recorded one overrun, no cuts and 10,100 calls out of 10,200 expected. This matches
[throttling](../crates/av-mods/src/runtime/budget.rs) to every second tick for 200 clean steps. The test used
an 8 ms step budget, so the default 5% share was 400 µs per guest. The trigger for the time spike remains
unknown. The other complete run measured 102.625 µs p50 with 500 subscribers and 13.927 ms p50 for the
100-module hot sweep, with a 98.083 ms p99 for that sweep. The figures do not establish reliable capacity.

**Implication** — one busy subscription can cost more than hundreds of light ones. The sweeps exercise
synthetic workloads. Actual call counts per game frame are still unknown. They exclude pathfinding, real mod work, startup,
save I/O and GPU cost. Profile the game before setting a supported mod count. Reproduce the one-listener test
after indexing subscribers. The number of visited subscribers should stay constant as idle mods are added.

## First delivery for issue 9

1. **Capture baselines first.** Record original, each fix alone and both together. Include four start edges,
   corners, grade-separated rail, shared freight track, tunnels, map colours and reload. Test the live path
   and the [traffic snapshot](../crates/av-sim/src/traffic_simulator/snapshot.rs). Explicitly supply compatible
   packages to integration tests. The existing [official suite](../crates/av-e2e/tests/official_wasm_mods_e2e.rs)
   can skip when its distribution folder is missing and expects five packages. Split the four public guests
   from the prototype fixture.
2. **Commute edges.** Reuse `NeighborCommuteEdges` and the mod's
   [traffic values](https://github.com/avenue-4/community-fixes/blob/5ba6e40/src/traffic.rs).
   Production readers already pass `false` for the legacy fallback. Remove the fallback and duplicate constants
   in [extension.rs](../crates/av-sim/src/extension.rs). Keep generic geometry and matrix lookup at both the
   search boundary and destination check. Test a third, asymmetric matrix to catch a disguised on/off switch.
3. **Previous connections.** Keep `PathPriorCheckTravelTypes`. A mask alone leaves hardcoded grouping in
   [path_finder.rs](../crates/av-sim/src/path_finder.rs) and rebuild policy in
   [traffic_simulator.rs](../crates/av-sim/src/traffic_simulator.rs). Add a validated table for travel mode,
   shared prior group and rebuild source. Let the package choose which modes share a group. The host stores
   and checks bits generically. Use one revision for live reads, rebuilds and worker copies. Include tunnel
   decisions and invalidation on reload. Preserve the old mask contract through a documented mapping based
   on existing transport data. If parity cannot be obtained from generic data, keep the old entry point isolated and
   keep #9 open until compatible packages and tests replace it. Never silently reinterpret old data.
4. **Map palette.** [The current map](../crates/av-networks/src/network_layout_view.rs) gives all added
   networks one colour. Add a palette-build event with the existing palette keyed by network type and an
   available exemplar query. Accept per-network ARGB overrides, including transparent. Compile once per
   palette, resource or settings revision. The guest chooses the property and the highway, road, hidden fallback
   in that order when the property is absent. Test two extra networks with different colours on the same map.
   Preserve original layering and alpha behaviour.
5. **Separate inclusion and style.** The inspected network prototype requests network 11 via
   `TransportMapExtraNetworks`. Community Fixes does not currently request it. Following #9, let Community
   Fixes supply the style when the network is present. Do not make installing the fix add a road to the map.
   Capture the legacy extra-network case without a style provider too. If it relies on the old implicit colour, migrate the requester to depend on the style
   package and test the paired release before removal. Do not make unrelated users install the prototype.
6. **Close the migration.** Retain provenance with the moved work, verify what remains in the engine before
   relocating credits, and run the exact repository search specified in #9. Also test that changing only
   guest data changes routes and colour. Text searches cannot establish behavioural independence.

## Proposed API for deeper changes

Use the least frequent interaction that expresses the change. The following table describes proposed
contracts for the SDK.

| Creator wants to | Contract | How multiple mods interact |
| --- | --- | --- |
| Change road access or colours | Publish a typed policy table on load or revision | Declare the merge unit. Preserve last-writer semantics for old rules. Use per-key merging with diagnostics for new maps. |
| Reject demolition or change a growth score | Pure decision with typed facts and current value | Ordered transforms. Document cancellation and precedence. Cache only when every input and revision is in the key. |
| Observe many changes | Filter by kind, region, component or changed column. Deliver ordered batches | Notify each subscriber once per batch. Coalesce only when intermediate events have no meaning. |
| Give a hospital a queue or a station a timetable | Register typed components and handlers on selected objects | Namespace schema and state by package. Deliver creation, update, removal and restore consistently. |
| Add an epidemic, logistics or market simulation | Schedule a system with declared reads, writes, dependencies and cadence | Run independent work from the same snapshot. Serialize competing writes or reject ambiguity before play. |
| Replace a route finder, demand model or utility solver | Claim a named versioned algorithm with defined inputs, results and invariants | One active owner per slot. Reject a second claim visibly. Allow observers and compatible pre/post transforms. |
| Expose a service to other mods | Publish versioned read models or typed messages | Resolve dependencies at load. Deliver at phase boundaries with quotas and cycle detection. No recursive guest calls. |

### Replacing route selection

The first slot is `traffic.routes@1`. A global `PathFinder::find_path` callback for every node would
hide the cost of thousands of crossings behind a friendly API. Make the unit of work a batch of requests.
An author may still implement one trip at a time inside the guest. For the exact input and output rules,
follow [the concrete contract](WASM-PROVIDER-CONTRACT.md#5-authoritative-traffic-execution).

```text
City open or rebuild      -> host projects the network, SDK caches it in the guest
Road edit                 -> host publishes changed pages and removed IDs
Unchanged topology        -> request batch only, plus changed dynamic facts
Inside the WASM instance  -> local search over cached adjacency and costs
Back in the host          -> validate, account once, commit, notify observers
```

**Independent proof.** Use a fixture with equal legal endpoints and two alternatives. Route A takes
10 minutes with two transfers. Route B takes 14 minutes with no transfers. Make both legal, with spare
capacity. The first package minimizes time and returns A. Freeze the engine, SDK and fixture hashes.
A second implementation using only the public SDK minimizes transfers and returns B. A third package
adds a five-minute penalty to A before selection. The time-minimizing provider must now choose B.
A dashboard receives a single committed result. The solver must compute each path. Permute IDs,
change costs, remove one edge, change the origin and repeat on a held-out graph.

Test each provider alone and then a conflicting pair. Record the owner and call counts. An always-delegate
guest, a hardcoded route or an implementation that runs both providers and discards one answer must fail
the suite. Compare currency, capacity, statistics, route events and replay hashes separately from the
chosen route. Replay equality is between identical configurations. A changed algorithm may change the city.

### Beyond traffic

| Domain | Next reusable contract | Proving mod |
| --- | --- | --- |
| Economy and growth | Demand inputs, candidate scoring, ordered allocations and balanced ledger entries | Housing market with rent, vacancies and a custom tax |
| Utilities and environment | Paged grids, graph flow constraints and changed supply fields | District heating with a seasonal demand model |
| World and content | Namespaced registries, prototype inheritance, resources, transactional build plans and undo | A new transit family with vehicles, stations, fares and build tools |
| UI, camera and rendering | Input actions, data bindings, panels, overlays, draw lists, resource handles and ordered shader passes | A replacement city dashboard with a custom congestion map |
| Regional play | Region snapshots, staged file operations, validation, backup and recovery | A regional freight market that survives city unload and reload |
| Total conversion | Versioned ruleset selecting providers, world generation, initial state, calendar, goals and required packages | A scenario with its own economy and progression, playable without a native plugin |

For genuinely new object kinds, split persistent names from dense runtime indices. Map existing IDs at the
codec boundary. The [13 fixed network kinds](../crates/mod-api/src/world.rs), travel masks, engine arrays,
tools, rendering and save writers all need review before promising a fourteenth fully integrated network.
Start with a custom component on an existing kind. Require a new-kind prototype to round-trip through build,
operate, save, reopen and demolish before marking the registry extensible.

## Implementation backlog

Each row is a child issue. Capture the baseline before changing behaviour. Keep #9 small enough to close
independently of the route solver.

| Order | Deliverable and primary code | Exit test |
| --- | --- | --- |
| 0 | Generate a capability matrix from `mod-api`, `av-mods` and `avenue`. Record declaration, guest codec, runtime dispatch, game call site, actual effect, mode and test. | CI rejects a newly advertised operation with a missing path. The SDK and launcher show unavailable features at load. |
| 1 | Complete #9 in the engine and Community Fixes as above. | On/off baselines plus asymmetric policy, alternate rail grouping and two-colour tests pass. |
| 2 | Index subscribers. Wire the existing `EdgeTable` whole-cell hook and preserve the fallback to legacy pair calls when no table answers. Then add dirty tile batches. | Reverse directions, partial overrides, order and rounding match. A full 64 × 64 sweep with complete table answers takes at most 4,096 guest calls per provider before batching. |
| 3 | Connect `SystemSpec`, add typed receipts and implement WASM object handlers. Close the command and lifecycle gaps used by the official packages. | A new station component schedules passenger updates, persists and cleans up on demolition. Two claimed providers conflict visibly. |
| 4 | Build snapshot pages, change tracking, transactional results and replayable worker execution. Start with read-only traffic analysis. | An overlay consumes deltas after a road edit. A delayed result from the old graph cannot affect the new one. |
| 5 | Ship `traffic.routes@1` with the original provider and a WASM provider. | Run the two-provider proof above with the live worker and deterministic path. Test timeout, invalid path, unload and capacity contention. |
| 6 | Repeat the pattern for economy, utilities, content and presentation. Add mod-to-mod contracts and a complete ruleset. | A second team can implement the cross-domain scenario from the SDK against an unchanged binary. |
| 7 | Make a WASM-only profile available in the launcher and engine. Gate the native builder, dynamic loading and native dependencies. | Install the four public mods on a machine without a Rust toolchain. Run play/save/reload with native loading disabled. Preserve content packages. Decide native deprecation separately after compatibility review. |

## Agent work order

Use this section to assign work to Opus agents. Start with **0A**, keep one integrator for the shared
schema and issue one packet per assignment. A packet is a reviewable change. Split long packets by
their listed test cases. Preserve the dependency order below even when different agents own the work.

### Before the first edit

- Identify the target engine branch, revision and applicable repository rules. The audit used the public
  engine. A private archive can have older docs, extra tools and different tests. Verify the public
  code paths on the intended integration branch. Preserve existing local edits.
- Record the exact four guest revisions and toolchain, enumerate actual packages under test and establish
  off/on baselines on that revision. Keep public release fixtures separate from local prototypes.
- The integrator owns schema tags, feature negotiation, CI workflow changes and shared test entry points.
  Reserve edits to `mod-api/src/{hooks,guest,wire,export,version}.rs` and `av-mods/src/runtime/dispatch.rs`
  through that owner. Other agents use distinct modules, fixtures or external guest repositories. Never
  allocate tags independently or regenerate a baseline merely to turn a red result green.
- A missing hook, a command with no effect or a path that works only against a fake world is a defect.
  Write the smallest failing behavioural test first. Implement the change, run the real guest, then
  deliberately bypass the changed behaviour to prove the test fails. Restore only that mutation.
  A skipped test, zero matching tests or a native-only harness is insufficient evidence.

### Assignment packets

Paths in this table are relative to `crates/` except the launcher, examples and external package repos.
Each packet includes a failure to demonstrate and the condition for handing it off.

| Packet and prerequisite | Owner and change | Evidence required before handoff |
| --- | --- | --- |
| **0A** first | Integration. Trace every hook, rule, decision, query and command from declaration through guest, runtime, site and effect. Generate a matrix keyed by operation ID, mode, capability, scope, support status and test. | Start with the discarded system command, ignored Parts, unsupported budget writes and missing table dispatch. A synthetic unsupported operation cannot be reported as working. Save vanilla and guest-on traces before edits. |
| **0B** after 0A | Performance. Port the [measured workloads](#measurements-and-their-limits) into `av-bench/src/workloads/wasm_mods.rs` and count subscribers visited, calls executed, input/output bytes and missed required steps. | Run 1 vs 100 loaded modules with one listener. Include a valid zero-length reply, the exact expected call counts, all aborted rounds and per-guest faults. No best-run selection. |
| **1A** after 0A | Simulation. Preserve the existing commute matrix. Implement the generic connection-group table, validation and shared revision for live, gather, snapshot and rebuild using the [#9 checklist](#first-delivery-for-issue-9). | Four edges, corners, different grouping, train/freight, stacked tracks, tunnels, live reload and stale mirror. Old binaries work unchanged. Changing only guest policy changes the output. |
| **1B** after 0A | Map. Add the palette-build adapter in `av-networks` and hook it up from `avenue`. The host provides typed colour data and the existing exemplar lookup. | Explicit colour, missing property, hidden alpha, highway then road fallback in guest, multiple networks and invalidation. Compare output pixels against the baseline. |
| **1C** after 1A and 1B | External guest and integration. Move policy to Community Fixes, exercise old and new packages against the same host, migrate requesters, then remove duplicate behaviour and move applicable notices. | Re-run #9's scenarios and search, inspect the engine diff for renamed switches. A release candidate cannot depend on locally patched guest manifests. |
| **2A** after 0B | Runtime. Build immutable ordered subscriber lists per hook and decision site. Refresh them on bind, failure, scope, enable, disable and reload. Check generational keys on dispatch. | With 99 idle packages, visit one subscriber. Preserve order, first-answer semantics, failover, cache invalidation and re-entrant defaults. Register a subscriber above hook 63. |
| **2B** after 2A | Traffic. Connect the existing `EdgeTable` guest call through runtime to the car-density site. First complete table wins. If all decline, preserve legacy per-pair fallback. Transpose once for reverse reads. | Verify asymmetric entries, no double processing and partial pair fallback. Measure a full table sweep. Add a separate batch call only for multiple dirty tiles actually consumed together. |
| **3A** after 1C and 2B | SDK and host. Land [registration and lifecycle](WASM-PROVIDER-CONTRACT.md#3-registration-versioning-and-ownership), call `bind_systems` before `notify_enabled`, distinguish added systems from replacements, validate grants, reject unhandled system commands with receipts. | A compiled Rust guest adds a system that executes once. A duplicate in the same guest, two competing guests, ID collision, stale owner and unknown target are refused. No double `SystemStep`. |
| **3B** after 3A | Objects. Translate guest type filters and handler IDs to real lot, building, network and vehicle events. Use one station queue as the first durable component. | Build, enqueue, step, save, reload, then demolish. Reload the package, recycle an ID and deliver a late event. No ghost queue, duplicate update or leaked state. |
| **3C** after 3A | Domain owners. Implement separately tested end-to-end paths for budget, demand, bridge, city-ready, founding and region replay. Use the correct lifecycle and city/region adapters. | Assert the actual budget line, demand cap, bridge placement and converted city after reopening. Unsupported contexts expose a reason. A package being loaded cannot satisfy this test. |
| **4A** after 3A | Simulation. Own the projection and ordered journal from `traffic_simulator/gather.rs`. Trace every topology and input invalidation. Start with a read-only overlay. | Pass the [revision trace](WASM-PROVIDER-CONTRACT.md#trace-that-every-implementation-must-reproduce). A one-edge change leaves unrelated pages untouched. Incremental and fresh projections have identical digests. |
| **4B** after 3A | Runtime. Own the metered persistent provider instance, bounded page transport, state machine, cancellation, reload and diagnostics. | Count one instantiation across multiple passes. Reject malformed pages and forbidden imports. Verify trap cleanup, cache keys, stale generations and backpressure without a game-thread callback. |
| **5A** after 4A and 4B | Traffic. Integrate a side-effect-free comparison runner, then enable the narrow one-way case in both worlds. Reuse [trip worker fixtures](../crates/av-sim/src/traffic_simulator/tests_trip_worker.rs). | Instrument every effect and compare one vs 32 requests, inline vs worker, cold vs warm. Shadow run causes zero writes. Invalid paths, a mid-search road edit and a failed return leg cause zero partial writes. |
| **5B** after 5A | Integration. Extend coverage through multimodal round trips and competing capacity. Freeze the engine and SDK. Assign an independent creator the second provider and a separate tester the pricing and dashboard packages. | Execute the [independent proof](#replacing-route-selection) with hashes and no engine imports in the guests. All supported paths work without delegation. Re-run after save and reload. |
| **6** after 3B, 3C and 5B | Domain owners. Take the [domain list](#beyond-traffic) one contract at a time. Start with economy, then utility flow. Give each its own validator, persistence, replay and second implementation. | Show an independently authored cross-domain scenario with a new component, an actual simulation replacement and a visible result. Keep core ID expansion separate from hooks. |
| **7** after 3B, 3C and 5B | Packaging. Add an engine and launcher profile that rejects native packages and dependencies before building or loading them. Exercise installed WASM and content packages. | Four public guests pass all applicable scenarios with the native builder and loader unavailable. Verify no compiler prompt, save recovery and a clear incompatible-package diagnostic. Retain the existing compatibility profile. |

After the baseline, 0B, 1A and 1B may proceed independently with schema coordination. Run 2A after
the performance baseline. Run 3B, 3C, 4A and 4B in separate areas after binding stabilizes. Serialize
work touching the same Rust file or the same fixture. Complete #9 as its own release unit.

### Prompt for each implementation agent

```text
Implement packet <ID> from docs/WASM-MODDING-PLAN.md at <revision>.
Read docs/WASM-PROVIDER-CONTRACT.md and the applicable repository rules first.
Your owned files are <paths>. Your prerequisites and fixture hashes are <evidence>.
Demonstrate the first missing behaviour, implement the smallest complete path, and test its real effect.
Keep all existing wire identities and vanilla results. Use isolated settings and preserve concurrent work.
If a needed contract is missing, report the precise missing fact or effect to the schema owner.
Do not invent a per-mod switch, bypass validation, weaken a gate or silently change an unrelated package.
Return changed files, commands with counts, before/after behaviour, mutation evidence, measured
calls and bytes where relevant, remaining limitations and the next dependent packet.
```

### Verification commands

Use the target checkout's pinned toolchain and lockfile. Run applicable groups only. The integrator owns
workspace-wide, release and hardware runs. Use fresh isolated paths for every automation session.

```sh
run_dir=$(mktemp -d)
export AVENUE_MODS="$run_dir/Mods"
export AVENUE_MODS_SETTINGS="$run_dir/ModSettings"
mkdir -p "$AVENUE_MODS" "$AVENUE_MODS_SETTINGS"

cargo test --locked -p avenue-mod-api --lib
cargo test --locked -p avenue-mod-api --test it
cargo test --locked -p av-mods --test it systems
cargo test --locked -p av-mods --test it dispatch
cargo test --locked -p av-sim --lib tests_trip_worker
```

For real-guest and performance checks, use the built distribution for the target revision. The current
official suite expects five archives. Split the public and prototype tests before using the four-archive
gate. Register new integration tests in the appropriate `tests/it.rs` harness. Keep a failing test for a
missing required guest, including when an environment variable points to an empty directory.

```sh
cargo build --locked --release -p monthly_report --target wasm32-unknown-unknown
AVENUE_NO_SKIP=1 cargo test --locked -p av-mods --test it wasm_real_guest
cargo run --locked --release -p av-bench -- --wasm-mods --check-budget --json "$run_dir/wasm.json"
```

The existing benchmark covers only its original workloads until 0B lands. The current five-archive
command below requires the matching distribution. In 1C add the separate public suite to CI and require
it to fail if any of its four packages or their in-game scenarios are missing.

```sh
AVENUE_NO_SKIP=1 AVENUE_OFFICIAL_WASM_DIST="${OFFICIAL_DIST:?Set the matching archive directory}" \
  cargo test --locked --release -p av-e2e --test it official_wasm_mods_e2e
```

## Compatibility, performance and release gates

- Follow [API versioning](../crates/mod-api/src/version.rs). Append new IDs and introduce new event types
  instead of changing 1.x host-to-guest layouts. Test old binaries with new hosts. Add explicit capability
  discovery for optional contracts. Use a major line only where compatibility requires it.
- Keep existing [runtime limits](../crates/av-mods/src/runtime/limits.rs) visible in tooling. The current
  64 MiB store, 1 MiB job input and 16 MiB job output constrain algorithms. One 1024 × 1024 grid of
  32-bit values is already 4 MiB. Measure guest memory plus host caches. Add session-wide limits for memory,
  pending work and total execution, including undeclared shares. The 5% admission cap covers declared shares.
- [Play uses epoch interruption and deterministic mode meters fuel](../crates/av-mods/src/wasm/engine.rs).
  A 25 ms hang guard is too long to serve as a frame budget. For authoritative replacements use deterministic
  work slices and commit order. Reserve throttling and coalescing for explicitly skippable work. If required
  work cannot finish, resume, replay or fail the unit visibly. Test this by injecting a slow provider.
- Retain the existing cold benchmark. Add repeatable 0/1/10/50/100/250/500-module tests, one busy listener
  among idle ones, realistic mixed packs, real 256 and 1024 cell cities, network edits, save/reload and long
  runs. Report p50/p95/p99 per frame and sim step separately, guest calls, bytes, validation time, peak
  resident memory, startup, cuts, stalls and worker utilization. Compare with the same replay without mods.
- Proposed initial acceptance targets for the reference machine are at most 5% extra p95 simulation time
  for the official pack and zero unexpected cuts. For a replaced algorithm compare **total** time including
  work displaced, graph transfer and commit against a matched native run. Publish the measured envelope per
  machine before advertising capacity. The 500-module probe is a stress case.
- For the route prototype, compare the same public solver compiled into the test harness and WASM,
  using the same inputs. The initial p95 target for gathering, copies, validation and commit overhead
  is at most 10% of the reference simulation step. Record actual algorithm time separately. Require
  zero skipped authoritative requests, zero per-node calls and zero full graph uploads on unchanged
  ticks. Run five paired trials with the same replay. Keep every result, including aborts. A failed
  correctness assertion invalidates the timing sample and blocks the gate. If limits are exceeded,
  profile by stage, reduce bytes or calls and repeat before tuning budgets. Never mask faults with
  a higher timeout or a more favourable baseline.
- For every migration run unmodded golden scenarios, modded baselines and replay checks across macOS, Windows
  and Linux. Mutate the policy or bypass dispatch to prove the tests fail. Keep the fast path free of event
  construction, snapshot copying and extra RNG draws when no subscriber needs them.

### Measured envelope

**Met on the reference machine with default settings** (second measurement, after the fixes below): 10 of 10
samples valid, zero panics, cuts, overruns, late ticks, late jobs and stalls, every pack mod still running at the end.
Pooled sim step p50/p95/p99: vanilla 3.632 / 11.655 / 19.580 ms, pack 3.547 / 11.662 / 19.499 ms over 2,865 steps each,
a pooled p95 ratio of **1.0007** against the 1.05 budget. Per-pair p95 ratios: 1.0117, 1.0047, 1.0065, 0.9839, 0.9859.
The mods took 0.0037 to 0.0053 ms per frame with 80 guest calls per pack run. The fixes between the two measurements:
the city adapter no longer lets a mod remove a simulator's own budget line (refused with receipt reason 12,
`SimulatorLine`), and `community_fixes` counts Space Ports and buildings from object-change notices instead of a
whole-city query each month or budget pass. The first measurement, kept below, is the reason these fixes exist.

**First measurement: not met.** Apple M1 Max (MacBookPro18,2, 10 cores, 64 GB), macOS 27.2.1, release profile,
worktree at `24b133949` plus the new test, 2026-12-12. The official pack is `autosave`, `community_fixes` 0.1.0,
`giant_city`, `nam` and `visual_clarity` from the integrator's dist. The test is
[`mods_perf_e2e.rs`](../crates/av-e2e/tests/mods_perf_e2e.rs):

```sh
AVENUE_OFFICIAL_WASM_DIST=<dist> AVENUE_NO_SKIP=1 SC4E2E_SLOTS=1 \
  cargo test --release -p av-e2e --test it mods_perf_e2e -- --nocapture
```

It loads Big City Tutorial from `GameData/Regions/Timbuktu` (4.7 MB, population 22,789) into a temporary user dir.
It runs five interleaved vanilla and pack trials, each in a fresh process with isolated mods folders. The game boots
deterministic, so each run reloads its mod host in play timing. Each run plays 10 warm-up days and then 90 measured
days at the fastest speed with drawing off. A sim step is timed from the start of one step to the start of the next on
the game thread. The headless test kernel runs one step per frame, so that time also includes the rest of the frame.
The live `sim-slice` span is not on this path. The gate requires valid samples, zero cuts and a pooled pack p95 at most
5% above vanilla.

**Default settings fail every pack run.** In all five trials the game panics during warm-up in the power simulator
(`line item null`). The cause is the default-on fix `b0411_phantom_budget_items`, which removes an empty budget line
the power simulator still reads. `community_fixes` alone reproduces the panic, and turning off that one setting stops
it. The vanilla side measured 3.256 / 10.868 / 18.711 ms pooled sim step p50/p95/p99 over 2,865 steps.

| Trial | Vanilla step p50/p95/p99 ms | Pack |
| ---: | --- | --- |
| 1 | 3.248 / 10.814 / 19.208 | game panic in warm-up |
| 2 | 3.280 / 10.933 / 18.585 | game panic in warm-up |
| 3 | 3.286 / 11.282 / 18.711 | game panic in warm-up |
| 4 | 3.227 / 10.790 / 18.836 | game panic in warm-up |
| 5 | 3.219 / 10.810 / 19.145 | game panic in warm-up |

**A diagnostic run without that fix is still invalid.** It set `b0411_phantom_budget_items = false` through
`AVENUE_PERF_MOD_SETTINGS`. `community_fixes` recorded 3 overruns and ended every run `Throttled(2)`, with zero cuts.
The timings below are reported but do not pass the gate. Pooled pack figures were 3.296 / 11.162 / 18.840 ms against
vanilla's 3.279 / 10.888 / 18.643 ms, or +2.52% at p95. Pooled frame p95 was 9.683 against 9.345 ms. The mods' own
time was 0.03 ms per frame, with 8 guest calls, 1,154 site calls and 82 bytes in. Peak RSS rose from 782 to about
865 MB. Cold mod startup, including compilation, took 346–385 ms. No step took longer than 50 ms.

| Trial | Vanilla step p50/p95/p99 ms | Pack step p50/p95/p99 ms | p95 ratio | Pack peak RSS MB |
| ---: | --- | --- | ---: | ---: |
| 1 | 3.297 / 10.888 / 19.495 | 3.275 / 10.969 / 19.066 | 1.0074 | 865 |
| 2 | 3.244 / 10.925 / 18.367 | 3.268 / 11.210 / 18.273 | 1.0261 | 865 |
| 3 | 3.291 / 10.920 / 18.819 | 3.248 / 11.132 / 18.570 | 1.0194 | 863 |
| 4 | 3.303 / 10.961 / 18.643 | 3.279 / 11.152 / 18.950 | 1.0174 | 868 |
| 5 | 3.255 / 10.797 / 19.248 | 3.443 / 11.394 / 18.936 | 1.0553 | 862 |

These first numbers do not support a capacity claim; the second measurement above does, for this machine only.
Still open: the step time includes the rest of the headless frame, because the test kernel's path has no sim-only span.
