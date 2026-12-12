# Avenue WASM provider contract

Implementation decisions for the [modding plan](WASM-MODDING-PLAN.md). This is a design for the next
additive API line. Only links to existing code describe today's implementation. Proposed type and package
names below become public only after the compatibility and in-game tests pass.

## 1. What a creator implements

A creator implements Rust traits against `avenue-mod-api`. The SDK owns registration, marshalling,
page assembly, cancellation and diagnostics. The public abstraction is a behaviour with a lifecycle.
Two independent packages can implement it. The default behaviour ships with the engine.

| Operation | Use it for | Resolution |
| --- | --- | --- |
| Replace | A different search algorithm | One selected provider for the whole slot and city. Vanilla owns an unclaimed slot. |
| Extend | A fare policy, object behaviour or new monthly simulation | An ordered set of handlers with bounded inputs and declared outputs. |
| Compose | Price edges, choose routes, report congestion | Run typed stages in order. Every stage sees a defined revision. Only the host commits to the world. |

A boolean is fine for a player's choice in the package. A host rule must describe a general property
such as a clearance, matrix or colour. Reject an engine switch whose only meaning is "run this mod's fix".
Require a second plausible value or an independent implementation and a test that actually uses it.

### A concrete Rust boundary

This standalone signature sketch is the minimum programming model. The SDK supplies the types, error
constructors and checked output writer. The sample provider deliberately delegates tricky trips and
demonstrates a local choice. Use this one-edge shortcut only to test the boundary.

```rust
#[derive(Clone, Copy)]
pub struct Edge {
    pub id: u32,
    pub to: u32,
    pub allowed: bool,
}

pub struct Trip {
    pub id: u64,
    pub from: u32,
    pub to: u32,
}

pub trait TrafficWorld {
    fn outgoing(&self, node: u32) -> &[Edge];
}

pub enum Route<'a> {
    Path(&'a [u32]),
    Unreachable,
    Delegate,
}

pub struct ProviderError;

pub trait RouteWriter {
    fn push(&mut self, request: u64, answer: Route<'_>) -> Result<(), ProviderError>;
}

pub trait PathFinder {
    fn solve(
        &mut self,
        world: &dyn TrafficWorld,
        trips: &[Trip],
        out: &mut dyn RouteWriter,
    ) -> Result<(), ProviderError>;
}

pub struct DirectRoutes;

impl PathFinder for DirectRoutes {
    fn solve(
        &mut self,
        world: &dyn TrafficWorld,
        trips: &[Trip],
        out: &mut dyn RouteWriter,
    ) -> Result<(), ProviderError> {
        for trip in trips {
            let direct = world
                .outgoing(trip.from)
                .iter()
                .filter(|edge| edge.allowed && edge.to == trip.to)
                .min_by_key(|edge| edge.id);
            match direct {
                Some(edge) => out.push(trip.id, Route::Path(&[edge.id]))?,
                None => out.push(trip.id, Route::Delegate)?,
            }
        }
        Ok(())
    }
}
```

**Every call to `outgoing` is local.** In a guest, the SDK builds this view over data already in that
instance. A borrow ends before returning to the runtime. The writer copies the edge IDs into its bounded
reply before returning. None of these references, vtables, Rust enums, boxes or slices cross the ABI.
A mock test may implement the same view over a small array. Use typed IDs in the production API.

Provide an adapter for a separate single-trip trait with a `find_path` method. Its batch loop calls
that method inside the guest. A provider may override the batch algorithm to share search work
across requests. Use a separate resumable form of `solve` for long searches as specified in section 6.

**Scope of the example check.** The Rust excerpt was compiled for native and wasm32. Four native
checks covered tie order, delegation, blocked edges and writer failure. A standalone WASM harness ran
108 combinations of IDs, destinations and blocked flags using a local three-edge graph with no host
imports. This checks the shape of the trait and local lookup. The Avenue SDK adapter, Wasmtime
integration, persistent graph and full path selection remain implementation work in packets 3 to 5.

### The same contract on both sides

Use `traffic.routes@1` for the versioned behaviour. The contract covers legal inputs, return values,
ordering, ownership and effects. An in-engine Rust facade selects a bound implementation outside the hot
loop. A vanilla adapter calls the existing search against its local world. A WASM adapter invokes the
SDK on its cached graph. Both must pass the same behavioural tests. Do not make the default solver
serialize its world or reconstruct a graph for API symmetry.

The vanilla adapter may borrow private engine types. A mod gets exactly the public facts required to
implement an equivalent choice. For each private input used by vanilla, classify it as a public fact,
a host invariant or an explicit limitation. A missing public fact blocks an equivalence claim. Preserve
the [original search](../crates/av-sim/src/path_finder.rs) and its timing, RNG and arithmetic on the
unclaimed path. The internal [TripWorld](../crates/av-sim/src/traffic_simulator/trip_engine.rs) mutates
traffic and reads engine objects. Re-exporting that trait or proxying every method into Rust would
break the cost model.

## 2. Technology decisions and evidence

| Decision for Avenue | Evidence and consequences |
| --- | --- |
| Keep core WASM, Wasmtime, `wasm32-unknown-unknown`, ABI v2 and Wire for the first release. | [Current host configuration](../crates/av-mods/Cargo.toml) pins Wasmtime 51.0.0 with a narrow feature set. Use one typed contract description for Rust adapters, encoding, docs and conformance tests. Preserve v1 and v2 hooks for old guests. |
| Adopt the interface and resource model of WIT. Defer a second runtime path. | [WIT interfaces, worlds and resources](https://component-model.bytecodealliance.org/design/wit.html) describe capabilities and owned or borrowed handles. [Guest bindings](https://docs.rs/wit-bindgen/latest/wit_bindgen/macro.generate.html) generate Rust export traits. [Wasmtime bindgen](https://docs.wasmtime.dev/api/wasmtime/component/macro.bindgen.html) generates typed host bindings. The [Canonical ABI](https://github.com/WebAssembly/component-model/blob/main/design/mvp/CanonicalABI.md) still defines lowering and lifting of lists and strings. Changing bindings alone cannot remove data movement. |
| Store a compact graph and changed columns in guest memory. | Borrow the contiguous buffer and offset conventions from [Arrow's columnar layout](https://arrow.apache.org/docs/format/Columnar.html). Implement only the small fixed-width layouts needed here. Avoid an Arrow dependency or a mandatory ECS rewrite. |
| Keep access rights and schedule dependencies explicit. | [Bevy's scheduling diagnostics](https://docs.rs/bevy_ecs/latest/bevy_ecs/schedule/struct.ScheduleBuildSettings.html) demonstrate detecting ambiguous access. Avenue must reject unordered conflicting writes for authoritative systems. |
| Separate durable mod data from transient execution state. | [Factorio's mod storage lifecycle](https://lua-api.factorio.com/latest/auxiliary/storage.html) is a useful precedent for per-mod persistence and restore restrictions. Use Avenue's existing attachments and transaction boundaries. |

Reopen the Component Model decision only for a concrete need such as a second guest language. Build an
isolated WIT prototype for exactly the same provider. Compare generated API, package size, cold and warm
startup, memory, copies, p99 and replay hashes using identical graphs and requests. Require full capability
and failure parity as well as the existing performance gates before switching. Keep one source of schema
truth across any experiment. Do not add a second mandatory format, network transport or global shared heap.

## 3. Registration, versioning and ownership

1. **Keep four version axes separate.** SDK crate semver, engine API line, call ABI and slot major evolve
   independently. Target API 1.2 after 1.1. If occupied, use the next free minor. Freeze old event layouts
   under the [1.x rules](../crates/mod-api/src/version.rs). A breaking route schema gets a new slot major.
   Never infer support from the SDK version.
2. **One definition.** Put the new public records, field order, stable tags, capacities and trait declaration
   in a small declarative Rust macro in `mod-api`. Follow existing Wire macros. Generate encoders and
   dispatch glue from those records. Keep hand-checked golden bytes independent. Add no required SDK dependency.
   Reserve IDs in one change before parallel implementation. Respect [HookSet's 128 bits](../crates/av-mods/src/runtime/state.rs)
   and the 64-bit scalar decision set. Add a bounded typed provider envelope and a separate registration
   declaration instead of allocating a hook and decision bit for every mod-defined message.
3. **Explicit opt-in.** Extend [export!](../crates/mod-api/src/export.rs) with an optional provider factory.
   Keep its one-type form intact. The macro emits the guest factory and routes new calls into a private
   provider instance. The package still has one `mod.wasm`. The loader checks a manifest contract against
   the registration from that exact module and the effective capability grant. Refuse mismatches before
   activation. Never let a generic command or a name alone claim a slot.
4. **Own the dependency direction.** `mod-api` defines portable records. `av-mods` depends on that crate
   and owns negotiation, Wasmtime, limits, lifecycle and byte validation. `av-sim` owns the domain adapter,
   facts, path legality and application. `avenue` connects session and city lifetime. Keep `av-mods` free
   of `av-sim` and `avenue` imports. No official package can link to those engine crates.
5. **One owner.** Preserve existing order rules for legacy hooks. For a new replacement, preflight the full
   proposed load set before publishing it. If two packages claim the same slot, reject the profile change
   and identify both packages. Preserve the previous valid plan on live edits. At cold start refuse the
   conflicting replacements and dependent packages. Vanilla may open an optional city. A city requiring
   a missing provider stays protected. No priority-based silent winner.
6. **Separate ownership from permission.** Reuse `SystemSpec` and the system catalogue to bind identities.
   An added system can step. A replacement needs its manifest grant, matching registered implementation,
   slot major and domain validator. Do not schedule a replacement again via `SystemStep`. Retain the full
   owner/name pair and reject collisions in derived numeric IDs. Never persist a slot number or `ModKey`.

Proposed manifest fragment for an authoritative route owner, to be added with parser and CLI support
in the same change. The existing parser rejects unknown fields. The profile grants the new replacement
capability separately from passive traffic observation. An ordered cost transform (`RouteCostTransform`)
needs its own capability, `transform-traffic-costs`, which grants that stage only and claims no slot.

```toml
api = "1.3"
kind = "wasm"
capabilities = ["traffic", "replace-traffic-routes"]

[runtime]
deterministic = "run"

[[providers]]
name = "metro_router"
replaces = "traffic.routes@1"
```

Reject `deterministic = "skip"` for an authoritative provider. A slot grant includes read access only to
the defined projection and submission of typed results. It grants no economy, UI, file or direct write
access. Validate grants again on reload and on every new session. Show the selected provider, reason for
any refusal, order, revision and activation boundary in diagnostics.

### Evolution and migration rules

Use the next free minor independently for each public release that adds wire features. For example, if
the #9 palette and prior table ship with 1.2, target 1.3 for providers and adjust the example above before
release. Old hosts must reject a newer mandatory contract up front. An old guest must still decode all
events it can receive. Never send a new payload under a recognized old tag. Negotiate optional contracts
at load. Fail required ones by name with the minimum supported version.

An ID in a package is a durable name. A numeric ID inside a session is an optimization. Use
the engine's existing generational [slot handles](../crates/av-mods/src/runtime/slots.rs) for loaded
modules and attach a separate city generation. Check for duplicate claims within a single registration
before comparing with other packages. Preserve the existing first-claim tests for legacy systems.
The new transactional profile check for replacements is stricter.

## 4. Data ownership and lifetime

| Data | Owner | Lifetime and recovery |
| --- | --- | --- |
| City objects, raw saves, scheduling, permissions | Host | Original source of truth. Only a validated domain commit changes world state. |
| Projection of nodes, edges and costs | Host publishes, route instance caches | Per city and provider generation. Rebuild from canonical pages. Never save a graph cache. |
| Temporary search queue, paths and indexes | Provider | Scoped to an acknowledged revision. Discard on stale input, cancellation, trap or reload. |
| Gameplay state such as passenger queues | Host-owned, mod-namespaced state records | Persist versioned committed data. The mod proposes changes in the same transaction as its effects. |
| Preferences and UI | Main mod instance | Separate from the worker. Publish a validated settings revision to simulation at a boundary. |

### One writer and a long-lived instance

Reuse the compiled module per compatible engine configuration. Keep the standard hook instance on the
game thread. Create one additional persistent execution instance **only for an active heavy provider**,
keyed by package generation, city generation and slot. In Play the existing [trip worker](../crates/av-sim/src/traffic_simulator/worker.rs)
owns it across passes. In deterministic mode an inline runner owns the same logical instance. Changes
of execution location invalidate the cache and require a rebuild from committed state.

The [current job entry point](../crates/av-mods/src/wasm/instance.rs) opens a fresh store for each job.
Keep it for independent jobs. It cannot retain the graph. Do not share a store concurrently, spawn a
thread per mod, hold the session lock during a call or borrow the game thread's [site session](../crates/av-mods/src/site.rs)
from a worker. Let the owner create and drop the instance on its own thread. A worker never needs
`Rc`, a live city handle or access to the UI. Allow only registration during provider setup. Reject
world queries, RNG imports, commands, spawning jobs and recursive calls from the solver. Reject any
attempt at side effects even when that module has more rights on the main thread.

The SDK can retain indexes and a workspace across calls. Require identical answers after a cold rebuild
from the same projection. Hidden mutable history must never decide outcomes. Compare warm and cold runs
in CI. A provider needing durable behaviour supplies a separate state schema through its companion system.

### Data transfer protocol

Push updates from engine change tracking. Keep the existing ABI v2 inbox. Require the 64 KiB negotiated
inbox for this optional contract. Use at most 60 KiB of payload per input or reply page, with the entire
encoded frame capped at 64 KiB. Split before encoding. Never send an oversize provider frame down the
allocating legacy path. Every reply is read and validated before the next call. Disallow empty replies
for required operations. Legacy notices keep their existing empty-reply meaning.

Use unsigned little-endian fields in declaration order, without padding. Start with one new provider
hook tag. The SDK dispatches its envelope privately. External guests cannot choose ownership by sending
a claimed mod ID. Associate the call with the actual loaded instance and slot.

| Envelope fields in order | Contract |
| --- | --- |
| `version:u16, op:u16, flags:u32` | Version 1. Reserve flags at zero. Reject unknown required operations and spare bits. |
| `city:u64, generation:u64, sequence:u64` | Opaque session generations and strictly increasing operation number. Never reuse after reload. |
| `graph:u64, inputs:u64, tick:u64` | Topology revision, revision covering costs, policies, settings and state, and authoritative sim step. |
| `part:u32, count:u32, payload_len:u32` | Zero-based part, total parts for this message and exact bytes following. Require checked arithmetic. |

The header is 68 bytes. Use a fresh sequence per logical message, including a continuation. Multipart
frames share a sequence and advance by part. A reply echoes identity and identifies its response operation.
Reject mismatched versions, revisions, duplicate IDs, missing parts, out-of-order pages, trailing bytes,
non-finite values and out-of-range indices before applying any result. Validate lengths against the actual
buffer and session quota **before** allocating. Use bounded cursors. A request ID is distinct from a page
sequence. Never wrap a live counter.

| Operation | Meaning | Completion rule |
| --- | --- | --- |
| `Open` | Send slot, dimensions, selections, schema and effective limits | Require matching `Ready`. Build no graph until the slot is selected. |
| `Begin`, `Page`, `Seal` | Publish baseline or delta from an explicit base revision | Acknowledge each page. Activate the new revision only after a complete, checked seal. |
| `Solve` | Ordered, bounded request set with a pinned revision | Exactly one final result per request in order. Explicit `Delegate` is a result. |
| `Continue` | Continue staged work identified by sequence and cursor | Return more bounded results or explicit progress. Enforce the total work limit. |
| `Cancel`, `Close` | Drop a pending operation or the entire session | Host invalidation takes effect even if the guest never acknowledges. |

Use stable numeric tags assigned in the SDK schema in table order, pin with golden fixtures and distinguish
request and response namespaces. Represent an error by a stable code plus bounded context. The host
must decode the expected response for that exact state. Track the last acknowledged revision on both
sides. A new game tick alone does not invalidate the topology.

### Avoid sending the city again

1. Project the traffic mirror to dense local indices in a stable order. Send only active nodes, directed
   edges, modes, transitions, restrictions, destination references and the columns the provider needs.
   Use separate topology and dynamic pages. In memory, offsets index contiguous adjacency ranges. Keep IDs
   stable within an epoch. Use page-local offsets or indirection so inserting an edge cannot shift every
   later page. On compaction issue a new epoch and invalidate dependent indexes.
2. Use [gather](../crates/av-sim/src/traffic_simulator/gather.rs) as the starting point. Build immutable
   host pages once per revision. Share those pages among eligible host consumers, copy only granted bytes
   to each guest. Count host scans separately. A full-city scan followed by a zero-byte reply is still work.
3. Mark changed pages at edits, including both endpoints, adjacent dependencies, deleted entities and
   newly invalid shortcuts. Keep a bounded revision journal. If a base is missing, cancel outstanding
   requests, drop the partial cache and re-seed. Never search a mixture of old and new pages.
4. Stream one page at a time. Apply updates while solving is stopped. If an update fails, discard the
   whole guest cache and restore from host data. This avoids requiring two full graphs in the 64 MiB store.
   Use fixed-capacity read and write buffers. Respect [Wasmtime memory lifetimes](https://docs.wasmtime.dev/api/wasmtime/struct.Memory.html)
   and reacquire memory after every call that may grow or move it.
5. Keep costs, occupancy and available capacity independent from topology. Send only dirty ranges. If
   there are no requests and no dirty data, make zero route calls. With requests and an unchanged graph,
   send zero topology bytes. No import, host callback or allocation per node expansion.

For an order-of-magnitude check, 1,048,576 dense cells with four 16-byte edges each consume 64 MiB for
edges alone. The graph would already exhaust the store before nodes, costs, stack and scratch. Use sparse
storage and a compact column projection first. Preflight the actual encoded size and declared workspace.
If it cannot fit, reject activation with needed and available bytes. Keep the last valid owner. A paged
regional solver is a later contract with explicit region requests at batch boundaries. Never silently
drop a district or raise the cap to make a benchmark pass.

### Trace that every implementation must reproduce

| Event | Expected traffic |
| --- | --- |
| Open city A with a route provider | One `Open` and one baseline stream at graph 17, inputs 4 |
| Route 32 independent requests fitting a page | One `Solve` plus reply if the output fits. No graph transfer or host lookups. |
| Advance ten unchanged ticks without trips | Zero provider calls and zero topology bytes |
| Change only a toll | Only changed cost records at graph 17, inputs 5 |
| Remove a road used by an in-flight result | Invalidate the old work, publish affected pages and tombstones at graph 18. Drop any late graph 17 answer. |
| Lose a page or skip a revision | Reject the incomplete update, rebuild once and verify the same graph as a clean open. |
| Open city B with coincidentally equal graph numbers | New city generation, fresh graph. No A results, handles or derived state survive. |

## 5. Authoritative traffic execution

The host supplies a directed graph, legal transition rules, prior groups, travel modes, transfers, edge
costs, available destination capacity, valid goals and request constraints. A request carries a stable
ID, leg, origin and destination selection, allowed start and travel masks, starting costs, maximum
length, traveller count, purpose and restrictions. A slot implementation can change the search objective.
The host decides whether the path may be applied.

1. **Create one seam.** Route both [live](../crates/av-sim/src/traffic_simulator/live_world.rs) and
   [snapshot](../crates/av-sim/src/traffic_simulator/snapshot.rs) searches through the same contract at
   the `TripWorld::find_path` boundary. First add a shadow runner which has zero effects. Compare host
   facts between paths on identical fixtures. Preserve native execution when unclaimed. Do not publish
   the slot until both paths run the real WASM module.
2. **Start conservatively.** The first active slice supports one-way trips with a known destination.
   Leave other cases on explicit `Delegate` and report counts. Expand to candidate destinations, return
   trips, mode changes, freight, ferries and neighbours. The release proof must complete supported
   nontrivial searches in WASM with zero delegation. A stub returning `Delegate` cannot pass.
3. **Batch only independent decisions.** Begin with a maximum of 32 requests and the page limit,
   whichever comes first. Preserve source order. Use a single request when the next one depends on its
   result. For shared capacity, validate sequentially against a staged host ledger. When A takes the last
   space, refresh the affected capacity and solve B again once in isolation. A second inconsistent answer
   fails that unit. Grouping must not change accepted trips. Test batch sizes 1 and 32.
4. **Validate before effects.** Accept a bounded ordered path of edge IDs, `Unreachable`, or `Delegate`.
   Verify endpoints, continuity, directions, mode transitions, prior checks, restrictions, capacities,
   costs, length and encoding bounds. Compute official accounting from canonical input. The guest cannot
   award funds or write traffic directly. A legal but deliberately poor route is allowed. The host cannot
   prove optimality or prove that every `Unreachable` answer was honest.
5. **Retain all observable semantics.** Populate the equivalent of end cell, reversible flag, goal mode,
   transfer cell, travel type mask, trip length, arrival count and compressed route. Preserve the original
   status values for failed, found and paused. Respect outward and return searches, unapplied trips and
   source completion. Audit [do_successful_trip](../crates/av-sim/src/path_finder.rs) as well as
   [perform_path_search and apply_route](../crates/av-sim/src/traffic_simulator/trip_engine.rs).
   An answer must enter the accounting path exactly once. Never call both native and guest effect paths.
6. **Stage, validate and publish.** Model the write set on `TripChunk`. Publish through a single ordered
   [application path](../crates/av-sim/src/traffic_simulator/apply.rs) only for the current generation.
   Emit events only for committed work. A required return leg must succeed before the round trip can
   affect the city. Do not apply half of a cancelled source. A sequence already committed cannot apply twice.

Keep `TripGoalCost` legacy behaviour when used alone. Reject combining that synchronous hook with the
first route replacement if the combination would require a guest call back onto the game thread.
Name both subscriptions and suggest the cost transform. Eliminate the incompatibility only after testing
equivalent cost semantics and worker replay. A normal route provider must keep worker eligibility in Play.

### Route scope

With a `traffic.routes@1` provider bound, every leg to a known place goes to the provider, on the trip worker and
inline in a deterministic run alike:

- one-way legs (freight);
- both legs of a round trip. The return leg is a request of its own, sent after the outward one is validated;
- the return leg of a multimodal round trip, which carries the game's preset transfer cell. The transfer cell is a
  hint to the game's own search. A provider answers over the published graph, where travel types change only at a
  transit switch.

Three kinds of search stay predeclared delegates. The game searches them itself and the host counts them:

- a search for candidate destinations;
- a continued search (the rest of a split trip), which grows the open set of the previous part;
- a resumed search, which is a delegated search that ran out of time.

A round trip affects the city only with both legs. A fault on either leg drops the whole source, so nothing of it is
written. Inside one `Solve`, the questions are checked against the host's capacity ledger in trip order: the first
leg takes the last space, and a later trip that finds its lot full asks nothing. Batch sizes 1 and 32 commit the same
city. With no provider bound, the trip pass takes its old path unchanged.

### Corner cells of a request rectangle

The host grows a lot by one ring of cells into each `RouteRect` of a request. It does not clamp the rectangle to
the map, so the rectangle's four corner cells are exactly the cells diagonal to the lot. The game never starts or
ends a trip on them. **The four corner cells of a request rectangle are never a start or an arrival cell.** A path
whose first edge leaves a start corner fails validation with `DiagonalStart`. A path whose last edge arrives on a
goal corner fails with `DiagonalArrival`. Either failure discards the source and pauses the provider, like any other
invalid path. A corner is a cell on an x edge and a z edge at once, so a rectangle one cell wide keeps its middle
cells. The SDK follows the rule: `TrafficWorld::starts` and `Trip::from` leave the start corners out,
`TrafficWorld::is_goal` is false on a goal corner, and `provider::sdk::is_corner` is the shared test.

### Cost transforms, components and messages

- For the pilot, a pricing mod emits sorted, unique pairs of edge ID and signed integer milliseconds.
  Convert a published baseline cost to integer milliseconds once using round-to-nearest, ties to even.
  Compose in resolved order using a checked signed 64-bit accumulator. Reject overflow, unknown edges
  and negative final costs. Keep original game time, accounting and arithmetic unchanged. Pricing affects
  the objective only. A tariff that moves money requires a separate balanced economy transaction.
- A station handler registers a type filter and a stable handler name. Deliver committed builds and
  removals in source order with a generational object key. Queue arrivals in passengers, serve the
  minimum of service capacity and available passengers, reject negative counts and overflow. A removed
  station retires its record and cancels outstanding service requests. Test save and reload between
  arrival and service and a demolition followed by ID reuse.
- Use a versioned read-only result topic for the dashboard. The host publishes one accepted result per
  request ID after commit. Deliver at the next observation boundary. Use an ordered sequence, a bounded
  queue and an explicit resync notice on loss for optional observers. An authoritative consumer must
  declare a dependency and backpressure the phase instead. Validate each recipient's rights separately.

### The commit point

Today's `ApplyMode::Reconciled` can salvage parts of a native worker result after a network edit.
Keep it for existing native work. Reject stale provider work **before** entering that path. For the
first version the transaction is a complete source, including its required legs and state deltas.
Retain source-local effects until validation. Use the existing phase cursor to prepare bounded work,
without exposing partially staged writes. Validate generations and source identity immediately before
publication on the sim thread. Reserve fallible storage before the final commit. Commit without guest calls
or other observers interleaving. Defer edits, saves and unloads to the next safe point during publication.
If a source cannot fit this model, leave its path delegated until an equivalent bounded commit is tested.
Do not label a multi-frame sequence of visible writes atomic.

## 6. Scheduling, failures and resource limits

Resolve additions, replacements and transforms at load. Topologically order explicit dependencies within
engine phases. Use stable resolved load order then declaration order for ties. Refuse cycles with a path.
Require a documented merge policy or a dependency for overlapping writes. A phase reads one snapshot.
Make results visible at the next defined boundary. Same-phase read-after-write requires a separate stage.
Deliver inter-mod messages in producer order at the next phase, with a schema major, byte limit and
receiver opt-in. A mod cannot relay permissions it lacks. No synchronous guest-to-guest call chain.

For traffic, freeze this sequence for version 1.

```text
apply inputs and edits
  -> publish topology and capacity revisions
  -> apply ordered cost transforms
  -> select routes using one active provider
  -> validate and commit in source order
  -> publish committed events to observers
```

The first implementation runs authoritative provider calls serially within their owner. Parallelize
independent systems only after identical results with shuffled worker completion. Use an explicit
simulation barrier for required results. The UI can render the last committed frame while waiting.
The host can pause an unfinished phase and resume it on the next frame. It cannot advance that
simulation step as if an answer had arrived. Keep wall-clock time out of simulation decisions.

### Initial operating envelope

These are engineering defaults for a measured pilot. Keep them in one versioned host configuration and
record them in the replay descriptor. Validate on representative cities before freezing them for release.

| Limit | Starting policy |
| --- | --- |
| Provider instance | One route owner per city, one solve in flight, current 64 MiB store limit. Reserve for all stores and host projections together. Start the pilot with a 128 MiB combined incremental route budget, including staging, caches and guest memory. Report committed bytes and process RSS separately. |
| Queue | Reuse the bounded worker channel, currently depth 4. Keep a full queue at the producer with a cursor. Cancel obsolete revisions. Never silently drop a required request. |
| Batches | Up to 32 independent requests, 60 KiB payload per page, up to 16 reply pages per solve. Cap a path at 16,384 edge IDs and the total by encoded bytes. Split a long answer across pages. Explicitly delegate before publishing any result for a request exceeding the supported path limit. |
| Deterministic work | Start with 20 million fuel units per call, at most 80 million per solve across calls, and 16 continuation calls per solve. Stop at the first limit. Charge page traffic, validation and imports separately. Bound baseline pages by the preflight reservation. |
| Progress | Add a resumable entry point alongside the simple `solve`. It receives a logical work allowance, holds a guest-local frontier and yields `Pending` with an increasing cursor at explicit work boundaries. Only the active request can resume. A trap discards the instance. |
| Latency | Preserve the live epoch watchdog. Measure it separately from the 8 ms reference simulation step, the 50 µs cold-frame gate and compute budgets. A watchdog event is a visible fault. |

Use a dedicated metered Wasmtime configuration for the new authoritative instances in both modes.
The existing [Play engine](../crates/av-mods/src/wasm/engine.rs) has fuel disabled. A store flag alone
cannot enable compiler instrumentation. Cache compiled modules per matching configuration, following
the [existing cache key](../crates/av-mods/src/wasm/aot.rs). Do not accept compiled native code from a package.
Bound host work independently because [fuel and epochs](https://docs.wasmtime.dev/api/wasmtime/struct.Config.html)
cannot interrupt blocking host work. Avoid blocking imports. Treat fuel exhaustion as an error. A cooperative yield has to happen before the trap.

Use canonical ordering and deterministic tie breaks. Represent new money and tariff values in fixed
integer units with checked arithmetic. Keep original floating-point operation order for vanilla.
For required providers, retain NaN canonicalization and reject non-finite domain outputs. Keep relaxed
SIMD and threads disabled. Preflight and reserve memories and tables, bound growth and fail the session
if the requested deterministic resources cannot be supplied. Avoid host time, entropy, unordered hash
iteration and scheduling-dependent input. Where randomness is needed, give each system an independent
versioned seed derived from stable world, system and step identity. See [Wasmtime's determinism guide](https://docs.wasmtime.dev/examples-deterministic-wasm-execution.html).

### Failure matrix

| Trigger | Required response | Regression test |
| --- | --- | --- |
| Unknown slot, version, missing grant or unsupported command | Fail binding or return a typed refusal with the operation name. Keep existing owners untouched. | Claim a newer major or forge a system ID. Assert zero effects. |
| Two replacements, cycle or undeclared overlapping writers | Reject the invalid plan before enable. Include names and dependency chain. | Swap discovery order. Verify the same diagnostic and owner. |
| Guest explicitly delegates | Use the original algorithm once for that request before effects. Preserve its status and timeline. | Compare with the ordinary route's committed effects and event count. |
| Road, occupancy, settings or owner changes during solve | Discard stale replies. Retain source order and reschedule after the new revision is acknowledged. | Demolish an edge and reuse a slot before delivering the old answer. |
| Invalid path, malformed response, duplicate sequence, quota or trap | Discard all effects for that source. Close the instance. Pause authoritative work at the last commit with a diagnostic. | Inject a broken last page after valid first pages. Hash the city and mod state before and after. |
| Wall deadline or worker death | Cancel and pause at the boundary. Offer restart from the last commit, or explicit owner change if the save allows it. Record the decision. | Inject a delayed result after a watchdog. No automatic switch to another simulated outcome. |
| Optional observer stalls | Coalesce only documented replaceable notifications. Expose dropped counts, throttle or disable the observer. | A slow dashboard must not change the simulation hash. |
| Missing required package or failed migration | Preserve the original save. Block writable load. Offer recovery from a copy with compatible packages. | Remove a required package and attempt autosave. Original file remains byte-identical. |
| Oversized map or sustained memory pressure | Refuse admission before claiming the slot. During work, roll back the current unit and report the shortfall. | Feed dense rectangular and maximum-size maps. Verify bounds, diagnostics and unchanged prior saves. |

**Failure and delegation are different outcomes.** Only an explicit valid `Delegate` or a predeclared
unsupported trip class may use the original algorithm automatically. A faulty replacement cannot silently
choose a different simulator after it has influenced the city. Replays must stop with the same fault
context if the recorded provider or execution configuration is unavailable.

## 7. Persistence, reload and diagnostics

- Store host-owned state as versioned, namespaced records keyed by stable saved object identity. Store
  per-object data in compact pages rather than allocating one attachment per object. Today's
  [attachment limits](../crates/av-mods/src/runtime/attachments.rs) include 4,096 records per mod.
  [ChunkedAttachment](../crates/mod-api/src/chunked.rs) handles up to 32 chunks of 60 KiB each per
  logical record. Budget both bytes and record count. Do not increase either by default.
- At a save barrier, finish an already publishing unit. Cancel uncommitted work and retain its next
  input cursor. Capture the committed host world and durable state at the same logical step. Persist a
  separate versioned descriptor for modded saves only. Include required package versions and hashes,
  provider slots, settings digest, resolved order, data pack hashes, schema revisions, runtime profile,
  limits and seed version. Preserve the original unmodded save layout. Exclude pointers, worker handles,
  raw WASM memory, compiled code, transient generations and graph caches.
- Restore into a staging world. Read records, migrate a copy through every supported schema transition,
  validate, resolve saved IDs, rebuild projections and compare state hashes before activation. Preserve
  optional unknown records byte-for-byte. Failed migration leaves the original untouched. Record and
  test whether removal is safe, requires a conversion, or must block opening for play.
- Extend [live reload](../crates/av-mods/src/runtime/live.rs). Preflight the new module, capability grant,
  graph fit and state migration before swapping generations. Swap at a barrier, then cancel obsolete work.
  If two generations cannot fit, require a restart and leave the current session intact. Closing a city
  clears all its handles and caches. Reopening uses fresh generations.
- Instrument each slot and phase with the effective owner, versions, requested and granted capabilities,
  graph revision, dirty bytes, bytes copied both ways, calls, visited subscribers, cache rebuilds, fuel,
  time spent gathering, validating, computing, waiting and committing, queue depth, peak memory, delegation
  counts by reason, traps, dropped optional events and rejected stale replies. Include request IDs and
  fault codes in logs. Keep city contents, personal paths and tokens out of diagnostics.
- Compare canonical state hashes at each committed source or phase in replay tests. On first divergence,
  report the package, slot, graph and input revisions, source order, request ID and first differing field.
  A warm restart, cache discard, save/load and fresh activation from identical inputs must agree.


### The `economy.demand@1` slot

The game's tax and economy modifiers of its twelve demand blocks, asked once per update
(`update_tax_and_economy_modifiers` in [demand_simulator.rs](../crates/av-sim/src/demand_simulator.rs)). The types
and rules are in [economy.rs](../crates/mod-api/src/provider/economy.rs) and
[schema.rs](../crates/mod-api/src/provider/schema.rs); a model implements `DemandModel` and is exported with
`avenue_mod_api::export!(Mod, economy = Model)`.

**Manifest.** The file is `mod.toml`, at the root of the package (`<id>.citymod`, a zip) next to `mod.wasm`. A provider
needs `api = "1.3"`, `kind = "wasm"`, the grant `replace-economy-demand` (`sim-read` and `sim-write` do not grant it,
and it grants neither) and one `[[providers]]` table:

```toml
id = "flat-demand"
name = "Flat demand"
version = "0.0.1"
api = "1.3"
kind = "wasm"
capabilities = ["replace-economy-demand"]

[runtime]
deterministic = "run"

[[providers]]
name = "flat_demand"
replaces = "economy.demand@1"
```

**Replacement system.** The host takes a provider declaration only after the module registered a system that
replaces the slot under the `[[providers]]` name. `export!(Mod, economy = Model)` (and `provider = Routes`) registers
it for the mod, named after the crate (`CARGO_CRATE_NAME`: the package `flat-demand` gives `flat_demand`), so the
manifest row above needs that name. `export!(Mod, economy = Model, name = "other")` picks another name. A mod whose
`Hooks::register` registers its own `SystemSpec { name, replaces: Some("economy.demand@1") }` keeps that one, and the
SDK then registers nothing.

**Values.** Every modifier is an `i32` in milli: the host sets `milli / 1000` as the game's `f32` modifier, so `1000`
is the factor 1.0. A value must be within -10_000..=10_000 (`MODIFIER_LIMIT_MILLI`), ends included; one value outside
it refuses the whole answer. The host neither rounds nor clamps what it accepts. An answer holds exactly one value
per block, in block order, each naming its block's `demand` id, or is `Delegate` with no values.

**Facts and rounding.** The host carries each fact times 1000 as an `i32`, rounded half to even, saturating, NaN as
0. `supply` and `demand_value` are whole units, not milli. The host expects no rounding of answers: do integer math
(`i64` intermediates) and end in the range, so every machine agrees.

**Stored versus nation economy.** The game's economy modifier of a block is `nation_economy_milli` plus, for
the commercial and industrial blocks, `stored_economy_milli` (zero elsewhere). An answer replaces the whole
modifier: to keep the game's value, answer the sum; the nation value alone drops the stored part. The tax modifier
is replaced the same way (the game's is its tax curve of `max * 0.1 / floor` plus `ordinance_factor - 1`).

**Delegate.** `Delegate` makes the game run its own update once; the next update asks again. A failing model, an
answer that breaks the rules or a trap switches the owner off: the game then skips the update and keeps the
modifiers it last committed, and does not resume its own algorithm.

### Writing a standalone guest crate

A provider mod can live outside the game workspace. The reference is
[flat-demand](../crates/av-mods/tests/fixtures/flat-demand):

1. `Cargo.toml`: `[lib] crate-type = ["cdylib", "rlib"]` (the `cdylib` becomes the `.wasm`; the `rlib` lets native
   tests link the crate), the dependency `avenue-mod-api = { path = "..." }`, an empty `[workspace]` table (so Cargo
   does not look for a parent workspace), and a `[profile.release]` of `opt-level = "s"`, `lto = true`,
   `panic = "abort"`.
2. `src/lib.rs`: a `Hooks + Default` type, a `DemandModel + Default` type, and one
   `avenue_mod_api::export!(Mod, economy = Model);`. Test natively with `DemandHarness` and `economy_entry()`.
3. Build: `rustup target add wasm32-unknown-unknown`, then
   `cargo build --release --target wasm32-unknown-unknown`; the module is
   `target/wasm32-unknown-unknown/release/<crate_name_with_underscores>.wasm`.
4. Package: a zip named `<id>.citymod` with `mod.toml` and that file as `mod.wasm` (`avenue mod pack` does this),
   put in the mods folder (`AVENUE_MODS`), then enabled in the launcher.

### Regional jobs

A region job reads one region folder and writes another. The guest never touches a file: the host does every
file operation. The types live in [region_job.rs](../crates/mod-api/src/region_job.rs); the runtime side is in
[jobs.rs](../crates/av-mods/src/runtime/jobs.rs) and the game side in
[region_job.rs](../crates/avenue/src/region_job.rs).

- **Command.** The guest queues `RegionCommand::SpawnRegionJob { kind, source, out, payload }` (Region group,
  tag 2). `kind` must be a declared job kind. `source` and `out` are bare folder names inside the regions folder.
  An empty `out` is refused: the host never derives a name. The payload holds at most 32 KiB. The command runs in
  live play only, in the city view and on the region screen. A deterministic run drops it.
- **Snapshot.** The host packs a `RegionJobInput { payload, snapshot }`. `snapshot.files` holds every plain file of
  `source`, sorted by `/` path; a link is refused. `snapshot.cities` gives each city save (`.sc4`) the host could
  read whole, with its surface network cells: `(x, z, network, edges)` for plain pieces, prebuilt pieces and
  bridges. `x` and `z` are the cell the engine says the piece occupies, `network` is the game's network type, and
  `edges` has bit 0 west, 1 north, 2 east and 3 south. A piece gives one cell per network type it carries.
  Tunnels, pipes and subways are not included. A file that is not a game save, or holds a piece the reader cannot
  follow, gets no entry. An entry with no cells means the city has no surface network.
- **Output.** The job hands back a `RegionJobOutput`: `Published { report, files }` or `Failed { message }`.
- **Validation.** Before writing, the host checks every file: a relative path, no `.` or `..`, no backslash, colon
  or NUL, no duplicate, no file that is also another file's folder, at most 4,096 files.
- **Staging and backup.** The files are written to a fresh folder under `RegionBackups/.staging`. An existing
  `out` is copied to `RegionBackups/<out>-<stamp>` and moved aside, then the staged folder is renamed into place. If
  that rename fails, the old folder is moved back. Then the guest gets `JobDone` with `Published { report, files:
  [] }`, or `Failed` with the job's message or the host's refusal. On the region screen it arrives within the frame
  pump; in the city view, at the next tick.
- **Limits.** Region jobs have bounds of their own (`REGION_JOB_BOUNDS` in
  [limits.rs](../crates/av-mods/src/runtime/limits.rs)): input up to 96 MiB, output up to 96 MiB, and a store of up
  to 256 MiB. A region over the input bound is refused by name from its files' sizes, before any file is copied. When a
  wasm guest's output is over its bound, the job fails and the error names the cap. Plain jobs keep their own bounds: 1 MiB input, 16 MiB
  output (1 MiB through a wasm guest's `job_output`) and a 64 MiB store. A mod may have up to 64 jobs queued.

### Demand cap relief

`EconomyCommand::SetDemandCapRelief { demand, building_type, amount }` (Economy group, tag 11, API 1.3) raises the
supply of the city demand `demand` by the mod's relief for `building_type`. A cap demand such as the I-HT Cap
`0x4c00` is the usual target. The demand's supply holds the sum of every building type's relief for that demand,
and the sum is recomputed when a relief changes and after each month. An amount of 0 removes one relief. An amount
that is not a number is refused. The command needs `sim-write` and an open city (it is refused on the region
screen). The relief is never saved, because the host takes it out of the supply it writes, and it ends when the
city closes. A demand the city does not have moves nothing until the city has it. The older
`SetTransientCapRelief { building_type, amount }` (tag 8) stays for guests built before tag 11. It names no demand
and always lands on the I-HT Cap. New guests name the demand.

### Read models (query 47)

A mod that provides an interface replaces its read model with `InterfaceCommand::Publish { interface, major, bytes }`
(at most 60 KiB, `MAX_READ_MODEL_BYTES`). Only the providing mod may publish it. Any mod with `sim-read` reads it
with `Query::ReadModel { provider, interface, major }` (query 47). The reply, also numbered 47, is
`QueryReply::ReadModel(Option<ReadModelData { revision, bytes }>)`. A publish becomes readable from the tick after
the one that sent it: the query answers the model as of the start of the tick. `revision` counts the provider's
publishes of that interface from 1. The reply is none before the first publish, once the provider stops running,
and after the city closes. Closing the city also drops any publish still waiting to be delivered, so the next city
starts from revision 1. "Once the provider stops running" holds even when no mod is left running: the tick boundary
still runs then and drops the models of the last provider to stop.

### User-left notice (hook 80)

When a mod that lists an interface as `uses` stops running (disabled or unloaded live, or switched off by the host),
each running provider of that interface that opted in to it (`Registrar::interface_handler`) gets one host notice
in its next `InterfaceMessagesEvent`, at the first tick boundary after the user stopped, ahead of that boundary's
messages. The notice is an ordinary `InterfaceMessage`: `from` is the user, `interface` and `major` the interface
it used, `kind` is `INTERFACE_USER_LEFT` (`0xffff`), `sequence` is 0 and `bytes` is empty. Sequence 0 marks a host
notice, since every mod's messages count from 1; check it with `InterfaceMessage::is_user_left()`. The event layout
does not change, so a guest built before the notice decodes it as a message of an unknown kind. A provider drops
what it keeps for that user (its rules, its subscriptions). A user therefore no longer has to renew its state every
tick (a lease) for the provider to notice that it is gone: sending at `Enabled` and on `SettingsChanged` is enough.
When the provider itself stops, its users are told by the `resync` flag instead, as before.

### Saved data within one call

Attachment writes (`AttachmentType::set`/`clear`, `ChunkedAttachment::set`/`clear`) are commands: the host commits
them after the guest's call returns. Within the same call, `get` answers the record as it was when the call began,
not the value just set. This is intended, not a gap: a call reads one consistent snapshot. A guest that handles a
batch of events in one call (a batching guest, or a hook batched per tick in a deterministic run, such as
`CommuteTrip`) and updates a record per event must fold the batch in memory and `set` once.

### Paged map notices (hook 79)

Hook 79, `GridPagesChanged`, is a notice for mods with `sim-read`. It lists the 16 x 16 cell pages
(`GRID_PAGE_SIDE`) of the watched maps whose values changed since the last tick. A map is watched once a mod reads it
with `Query::Grid` or `Query::GridRect`. The event is `GridPagesChangedEvent { revision, pages }`, where each page is
`GridPage { kind, page }`, sorted by map then page. Pages are numbered row by row from the north-west corner:
`(z / 16) * ceil(width / 16) + x / 16`. `grid_page_of` and `grid_page_rect` convert between cells and pages, and
`grid_page_rect` gives the rectangle to read again with `GridRect` (query 39, at most 256 cells a side). One event
holds at most 4,096 pages (`MAX_GRID_PAGES`); more changed pages arrive in further events of the same tick with the
same revision. A tick with no change sends nothing. With no running subscriber the host reads and compares nothing.
A map too large to read whole is not compared and gets no notice.

### Rulesets

A scenario or total conversion is a package with a `[ruleset]` table (API 1.3). The parser is in
[manifest.rs](../crates/av-mods/src/manifest.rs), the binding check in
[systems.rs](../crates/av-mods/src/runtime/systems.rs) and the save record in
[attachments.rs](../crates/av-mods/src/runtime/attachments.rs). The reference package is
[island-scenario](../crates/av-mods/tests/fixtures/island-scenario).

```toml
[dependencies]
flat-demand = ">=0.0.1"

[ruleset]
id = "island_economy"     # 1 to 64 bytes of a-z, 0-9, '_', '.', '-'
version = 1               # from 1
providers = { "economy.demand@1" = "flat-demand" }
initial = { name = "Isle", funds = 50000, year = 2000, month = 1, day = 1 }
goals = [ { id = "pop10k", label = "Reach 10,000 residents" } ]
```

- **Providers.** Each pinned mod must be a required (not optional) dependency, or the manifest is refused
  (`ruleset.providers`). Once the systems are bound, each pinned slot must be owned by the mod it names. If not, the
  ruleset package is refused with `RulesetProviderMissing { slot, wanted, bound }`, and so is every mod that needs it.
  The provider itself keeps running. A ruleset enabled live is checked the same way against the running mods.
- **One ruleset.** If more than one package with a ruleset loads, every one of them is refused with
  `RulesetConflict { ruleset, with }`, naming the others. No order picks a winner. Both refusals are host-only and
  never on the wire.
- **Initial state and goals.** `initial` follows the founding rules (a one-line name of 1 to 64 bytes, funds that are
  not negative, a real date). `InitialState::date()` gives the date as the game keeps it: the Julian day number, with a
  0-based month. The host does not found the city itself. The ruleset's guest sends `WorldEditCommand::FoundCity` on
  `CityOpened` for an unfounded city, so it needs `world-write` and `world-edit-bulk`. Goals are labels only: the
  guest evaluates them and shows them in its own panel.
- **Saves.** A save made while a ruleset runs stamps the ruleset package in the compatibility stamp, even when it
  declares nothing about save compatibility. The stamp is then written as layout version 2, which adds the
  ruleset's id, version (`u32`) and package after the entries. A stamp without a ruleset keeps layout version 1, byte
  for byte. A vanilla save gets no stamp. The city opens only under a ruleset with the same id at the saved version or
  a later one. Otherwise it is refused, and the message names the ruleset, its version and its package
  (`Mods::ruleset_refusal`, used by the game's open check). Opening the city without the ruleset does not drop it: a
  later save still names it.
- **Deferred.** World generation, a custom calendar (month length, years beyond the founding date), map size and
  region scenarios.
