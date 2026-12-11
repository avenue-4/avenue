# Architecture

Avenue is a native Rust + `wgpu` reimplementation of SimCity 4 Deluxe. Its behaviour matches the original game;
this file records the design decisions and conventions of the code base.

## Where compatibility applies

Compatibility is about BEHAVIOUR. It does not apply to how the plumbing is written.

Stays identical to the original:
- the simulation, the game rules, constants, RNG, and any order of operations that changes a result;
- file formats and saves (both games must read each other's);
- UI behaviour: what each control does, which windows open, and their layout;
- the visual result: what reaches the screen;
- the numeric class, interface and resource ids that appear in saves and `.dat` files.

May be modern, as long as the observable result is the same:
- the graphics driver (a native wgpu renderer with batching, persistent buffers and caches);
- screen composition, audio output, windowing, input and platform glue;
- internal data structures and helpers;
- threads for non-simulation work, and for simulation work under the rule in "Multithreading";
- Rust idioms: ownership through `Rc`, traits and enums instead of hand-written vtables or manual refcounts.

Memory-safety bugs of the original (buffer overflows and the like) are fixed and commented.

Hash containers use `framework::collections::{HashMap, HashSet}` (fixed SipHash keys), never std's `RandomState`
ones: a per-process hasher changes iteration order from run to run and would break determinism.

## Determinism

`framework::clock::deterministic()` selects a bit-exact mode used by the test kernel and the differential suites.
Anything that only improves live performance (caches, proxy zoom, prewarming, decoupled frame pacing) is gated on
`!framework::clock::deterministic()`, so the simulation is identical with or without it. Floating point that the
original takes from libm goes through `framework::x86_libm`; sorting, hashing and shuffling that affect results use
the libc++-compatible implementations in `framework::libcxx`.

## Crates

| Layer | Crates |
|---|---|
| Framework | `framework` (strings, RNG, variant, time, objects and roles, libc++ helpers), `persist` (DBPF), `av-base` (app lifecycle), `av-image` (images, FSH), `graphic` (buffers, drawing, fonts, wgpu driver), `av-win` (UI, HTML), `script` + `lua50-sys` (embedded Lua 5.0), `av-sndcodec` (audio), `sound`, `net` |
| Game base | `av-api` (traits of the game's interfaces, ids, value types, the services table `ctx()`, the message catalog, `av_api::prelude`); `av-iface` is its re-export shim |
| Game | `av-scene3d`, `av-lib`, `av-res`, `av-core`, `av-sim`, `av-city`, `av-region`, `av-terrain`, `av-networks`, `av-automata`, `av-effects`, `av-audio`, `av-disasters`, `av-advisors`, `av-view`, `av-render`, `av-ui`, `av-lua`, `avenue` (application, boot and the executable) |
| Mods | `mod-api` (the mods' API), `av-mods` (host: discovery, order, settings, runtime, site layer), `mods` (list of linked code mods); code mods under `mods/` (see "Mods") |
| Testing and tooling | `av-test` (test kernel and Lua scenario runner), `av-testkit`, `av-e2e` (end-to-end suites), `av-derive` (proc macros), `buildinfo`, `tools` |

## Design decisions

1. **Interfaces live in `av-api`.** A class of a higher crate that a lower crate calls directly becomes a trait in
   `av-api`. Singletons and static functions: `avenue` installs the implementation at boot.
2. **Ownership: `Rc<dyn ISC4X>`, `&self` methods, state in `Cell`/`RefCell`.** Game objects live on the game
   thread. Parallel work runs on data only (grids, copies); the game thread applies results and dispatches.
3. **Global services** are typed slots reached through `ctx()` / `av-api`; no crate keeps a private copy of a
   global.
4. **Injection hooks** (`set_*` taking `Option<Rc<dyn ...>>`) are wired to the real object in
   `crates/avenue/src/app/inject/`. An unwired hook panics when the game reaches it.
5. **Typed messages.** Each message id has one typed message (`MessageId`: `const ID`, `type Data`), so sender and
   receiver agree at compile time; a slot that carries one of several known types is a closed enum.
   ```rust
   framework::message!(pub OccupantInserted = 0x99ef1142 { data3: u64, unknown: dyn ISC4Occupant });
   let m = make::<OccupantInserted>(&OccupantInserted { data3: 0, unknown: Some(occ) });
   if let Some(d) = receive::<OccupantInserted>(&*msg) { /* d.unknown: Option<Rc<dyn ISC4Occupant>> */ }
   ```
6. **Resources and streams** are passed as interface traits (`Rc<dyn IGZFile>`, `&dyn IGZIStream`), never downcast
   to a concrete handle.

## Object model

There is no runtime COM. Game objects are plain Rust structs that live in an `Rc`; cloning the `Rc` is the
reference and dropping it the release.

**Objects.** Every shared object implements `framework::Object` (`crates/framework/src/object.rs`). An object that
travels without its type (a message payload, a variant, an entry of a generic list, the product of a class factory)
is held as a `DynObj` (`Rc<dyn Object>`).

**Getting an interface.** A caller that needs an interface of an object it holds asks for it by type and gets the
very `Rc` the object hands out for it, so nothing is cast:
```rust
let ser = obj.role::<dyn IGZSerializable>();   // Option<Rc<dyn IGZSerializable>> (through RoleLookup)
```
Where the concrete type is known, a plain coercion (`foo as Rc<dyn ISC4Foo>`) or a typed accessor on the trait
(`fn as_x(&self) -> Option<&dyn IX>`) is used instead; `role` is for objects whose type the caller does not know.

**Declaring what a class answers.** A class lists its interfaces in its `impl Object` block with `interfaces!`;
a missing `impl IFoo for SC4Foo` is a compile error. An arm can forward to a member or a base object:
```rust
impl Object for SC4Foo {
    framework::interfaces! { SC4Foo {
        dyn ISC4Foo,                                       // the object itself
        dyn IGZMessageTarget2 => |o| o.target.clone() as Rc<dyn IGZMessageTarget2>,
        struct SC4Foo,                                     // the concrete class
        _ => |o| o.base.clone() as DynObj,                 // anything else: a base object
    } }
}
```
A class whose answers depend on its state writes `Object::by_id` by hand and returns objects with `answer!`.
A class created by a factory where the caller only has the id publishes all its roles when it is born
(`roles!` with `born`).

**Role slots.** `role_slot!` gives an interface or class type a typed slot (`crates/framework/src/concrete_slot.rs`)
holding weak references to the live objects published for that type. `publish_role` records an object and
`role_of` finds it again from any handle to the same object by identity. Slots never keep an object alive and are
allocated in a deterministic order.

**Reference counts.** The `Rc` is the count. A few classes keep a real count because the original's behaviour
depends on it (for instance a last release that runs a shutdown); they are listed in `framework::refcount` and
reached through `refcount::{add_ref, release, get}`.

**Numeric ids.** Class ids (CLSIDs), interface ids and the `u32` type tags of saves exist only at the persistence
and DBPF boundary: the codecs, the resource manager's by-key lookups, the save's serializable factories and the
Lua bridges. `InterfaceId` / `interface_id!` ties an interface to its number for those boundaries; everywhere else
code uses types.

## Types in signatures

| C++ | Rust |
|---|---|
| `cIFoo*` (in) | `Option<&Rc<dyn IFoo>>` |
| out `cIFoo**` | returned `Option<Rc<dyn IFoo>>` |
| `cIFoo&` | `&dyn IFoo` |
| `cIGZString const&` / `&` | `&RZString` / `&mut RZString` |
| `float*` used as a vector of N | `&mut [f32; N]` |
| out `T*` that may be null | returned `Option<T>` or tuple |
| `std::vector<T>&` / `std::list<T>&` | `&mut Vec<T>` |
| `std::set/map` keyed by pointer | `BTreeSet/BTreeMap<ByAddress<..>>` (`framework::libcxx`) |
| `std::unordered_*` | `framework::libcxx::UnorderedSet/Map` (libc++ bucket order, where order is observable) |
| C enum | `#[repr(transparent)] struct X(pub u32)` with a `pub const` per value |

## Code standard

Code reads as clean, idiomatic Rust with the same behaviour. Idiom never changes the order of operations, float
evaluation, RNG consumption or iteration order.

- Ownership and types: no raw pointers, `static mut` or global mutable state outside `ctx()` and the platform
  boundary; enums or newtypes for ids, flags and states instead of bare integers; `Option`/`Result`/tuples
  instead of out-parameters and sentinel values; no `Rc<RefCell<_>>` where plain ownership works.
- Control flow: iterators and `match` instead of index loops and flag variables; early returns; names say what
  things are.
- Errors: no `unwrap()` on data or I/O; `expect("why this cannot fail")` only for real invariants; bad game data
  never panics.
- `unsafe` only at FFI and OS boundaries, each block with a `// SAFETY:` comment.
- Structure: one concept per module, `pub` only what other crates use, no dead code, no `#[allow(..)]` without a
  reason on the same line.
- Zero compiler warnings; `rustfmt --edition 2024 --check` passes; OS APIs sit behind `#[cfg(target_os)]`.

## Multithreading

Parallel code is allowed when the result is bit-for-bit the same as sequential order: grids split by band,
reductions combined in sequential order (float addition is not associative), RNG consumed in the same order,
events dispatched by the game thread. `AVENUE_THREADS=1` forces sequential mode.

## Platform choices

- wgpu instead of DX7/OpenGL; winit instead of SDL; cpal for audio output; crates for PNG/JPEG/MP3.
- No launcher and no Steam authentication. The intro movies play first as in the original (only the last is
  skippable by a key or click). Off with `-intro:off` or `AVENUE_NO_INTRO=1`, and in automated runs
  (`AVENUE_BACKGROUND` or `AVENUE_SECONDS` set; `AVENUE_INTRO=1` forces it). Resolution and window mode come from
  the game's own command line (`-w`, `-f`, `-CustomResolution:`) and its preferences.
- User folder: a copy of `~/Documents/SimCity 4` in `~/Library/Application Support/sc4port/Documents`
  (`AVENUE_DOCUMENTS=` overrides). The game never writes to the real saves unless run with `--real-user-dir`.
- The frame stays on the GPU: the wgpu driver renders the 3D, the GUI is drawn by `av-win` in software into a UI
  layer (the 3D view's area is a hole), its changed tiles are uploaded, and the window's presenter composites the UI
  over the 3D (`avenue::platform::frame`, `graphic::wgpu_driver::compositor`). The 3D is rasterized at the window's
  physical resolution (HiDPI) while the game, its camera and the GUI keep the logical size; automated runs render at
  scale 1. Readbacks (the region thumbnail written into saves, screenshots) are at scale 1, identical to the
  original, and render into scale-1 targets that are never part of the normal frame path.
- Networking (EA's servers) is out: those servers no longer exist.

## Mods

The base game stays 1:1. Mods are the only place for gameplay or visual changes, every mod is off by
default, and with no mod loaded the game is the original: each hook site is `if !ACTIVE {default}`, one relaxed
atomic load and a branch, and the closure that builds the event never runs, so no code, RNG draw or order of
operations of the original moves. docs/MODDING.md is the guide for authors.

**Crates.**
- `crates/mod-api`: no dependencies, builds for wasm32. The `Hooks: Send + Sync` trait (`&self` methods, each of one
  kind: notice, cancellable → `Flow`, replacement → first `Some`, collection, worker `job`), the `Hook` enum, the
  events, the hosts (`SimView`, `SimHost`, `DrawHost`, `JobHost`), `Command`, `Registrar`, attachments, the wire
  encoding and `export!(T)`. A host is valid for one call only. A mod queues `Command`s; the site applies them in
  queue order after the hook returns, so a mod never mutates the simulation.
- `crates/av-mods`: the host. Discovery (linked mods and `.citymod` packages), manifest, load order, choices,
  settings schema/values/page, the `Mods` runtime (load, `wants(hook)`, per-hook dispatch, per-hook budgets and the
  overrun policy, jobs, in-memory attachments, stats, log), the Mods-screen model and the wasmtime runtime.
- `crates/mods`: the generated list of the linked code mods (its build script reads its dependencies and emits
  `Vec<av_mods::Linked>`). The official code mods are Rust crates under `mods/<name>/` (`autosave`,
  `community_fixes`, `giant_city`, `nam`, `visual_clarity`) with `avenue_mod_api::export!`; they are compiled into the game.
  The examples for mod authors (`examples/mods/template`, `examples/mods/monthly_report`) build with the workspace
  and are not linked.

**The site layer** (`av_mods::site`). The loaded runtime lives in a thread-local `Session { mods, world, apply }`
(`world: Box<dyn WorldView>` for reads, `apply: FnMut(WorldCommand)` for writes) behind `static ACTIVE: AtomicBool`.
One function per wired hook (`site::tick`, `month`, `vehicle_spawn`, `vehicle_path`, `vehicle_keep_alive`,
`vehicle_despawn`, `commute_trip`, `trip_goal_cost`, `edge_density`, `traffic_network`, `traffic_frame`,
`traffic_draw`) is reachable from any crate with no handle. A site takes the session out for the length of the call,
so a call made from inside a hook gets the default; queued commands are applied in order, then the session is put
back. `avenue::mod_boot` boots at PreFrameWorkInit (`Mods::load` = discover, order, register,
settings) and installs the session; quitting drops it.

**Threading contract.** `Mods: Send`, owned by the thread that runs the simulator. Hooks are `Send + Sync`, so a
mod keeps its state behind its own lock. Sim hooks are only called from the sim thread. Draw hooks
(`traffic_frame`, `traffic_draw`) are called from the thread that runs `DoAnimationTick`, the same main thread
today; when draw moves to another thread it gets its own session and the API does not change. A thread with no
session sees the defaults. Jobs run through `Spawn` (a thread in Play, inline in Deterministic).

**Folders and environment.** Mods: `~/Library/Application Support/sc4port/Mods` (macOS), `$XDG_DATA_HOME/sc4port/Mods`
(Linux), `%APPDATA%\sc4port\Mods` (Windows), one `.citymod` package per mod; `AVENUE_MODS` replaces it. Settings:
`<config dir>/sc4port/ModSettings`; `AVENUE_MODS_SETTINGS` replaces it. It holds `choices.toml` (enabled and trusted
mods, per user), `<id>.toml` (each mod's settings) and the unpacked content of loaded packages. Writes are atomic.
Automated runs never read the user's folders: the test kernel (`av_test::Kernel::boot`, through
`avenue::mod_boot::isolate`), the game binary in an automated run (`AVENUE_BACKGROUND` or `AVENUE_AUTOMATED`) and
every other automated run use empty folders of their own unless the caller named others, so every mod is off
there and the kernel, the bank, the crawler and the gate run the original game.

**Where each hook attaches.** All sites are on the game thread.

| Hook | Port site |
|---|---|
| tick (and jobs, systems through `Mods::tick`) | `av-ui` `simulator.rs` `on_tick`, both loops, after `simulate_agents`, unpaused passes |
| month | `simulator.rs` `simulate_time_passage`, after the month message |
| vehicle_spawn (`Cancel` → `return false`) | `av-automata` `traffic_automata.rs` `maybe_spawn_automaton` |
| vehicle_path | same file, `choose_random_path` |
| vehicle_keep_alive (`Cancel` = keep) | `should_keep_alive` (Lifespan), `recall_automaton_from_network` (Recall) |
| vehicle_despawn | `remove_automaton` |
| traffic_network | end of `handle_post_city_init`, and a dirty flag set where the network occupants are inserted or removed, flushed at the start of `do_animation_tick` |
| traffic_frame, traffic_draw (`seconds = 0` when paused) | `do_animation_tick`, before the base tick |
| commute_trip | `av-sim` `path_finder.rs` `find_path`, on return 0 or 1 |
| trip_goal_cost | `path_finder.rs` `do_successful_trip`, after `max_trip_length` is set |
| edge_density | `av-sim` `traffic_simulator.rs` `get_traffic_edge_density` |
| settings_changed, job_done, system_step | inside `av-mods` (`edit_setting`, `Mods::tick`) |

day_ready, place_lot, script_command, system_agent and system_message have no site yet ; with
no subscriber nothing runs.

**The Mods screen** (a av-win dialog, `av_ui::mods_screen`, model in `av_mods::screen`): opened by a "Mods"
button beside Credits on the Play Options dialog in the region
and the city, only when at least one mod was discovered; with none the dialog is the original's. It is drawn from
a generated UI script by the game's UI script service, so it uses the original's controls. One row per mod: on/off,
name, version, authors, description, status (off, running, not loaded with the reason, failed), a Settings button
when the mod has settings, the restart notice and paging. The settings page is generated from the schema (toggle,
-/+ steps, next option, line input) with Defaults; an edit is checked, saved at once and handed to the running
mod as `settings_changed`. Enabling or disabling applies at the next start.

**Robustness.** No `av-mods` function panics on bad input; errors are values. A mod that fails to register is off
for the run. A hook that panics, or overruns its budget under the overrun policy, switches its mod off and is
recorded in the stats and log; the game keeps its default answer.
