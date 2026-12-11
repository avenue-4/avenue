# Modding Avenue

Avenue is a faithful reimplementation of SimCity 4 Deluxe. Mods are the only place for changes to
gameplay or visuals. Every mod is off by default, and with every mod off the game is the original: each hook
site is `if !ACTIVE { the original's code }`, one relaxed atomic load and a branch, and the closure that builds
the event never runs.

The design is in `docs/ARCHITECTURE.md`, "Mods". This guide covers how to make a mod. The API is `crates/mod-api`.

## Kinds of mod

| | native (linked) | wasm | content |
|---|---|---|
| what it is | a Rust crate under `mods/<name>/`, compiled into the game | `<name>.citymod` in the mods folder, with `mod.wasm` | `<name>.citymod` with plugin files |
| API | `mod-api` hooks, settings, attachments | the same source, built for wasm32 | none: it adds or overrides resources like Plugins |

Rust has no stable ABI, so a native mod is built with the game and adding one takes one line in
`crates/mods/Cargo.toml`. The wasm host (`av-mods`, wasmtime `=51.0.0`) is in place; the guest side of the API
(`mod-api/src/guest.rs`) is not written yet, so the examples here are native.

## Where things live

| | macOS | Linux | Windows |
|---|---|---|
| mods folder (packages) | `~/Library/Application Support/sc4port/Mods` | `$XDG_DATA_HOME/sc4port/Mods` | `%APPDATA%\sc4port\Mods` |
| settings (`choices.toml`, `<id>.toml`) | `~/Library/Application Support/sc4port/ModSettings` | `$XDG_CONFIG_HOME/sc4port/ModSettings` | `%APPDATA%\sc4port\ModSettings` |

`AVENUE_MODS=<dir>` replaces the mods folder and `AVENUE_MODS_SETTINGS=<dir>` replaces the settings folder (tests,
portable installs). `choices.toml` holds what the player turned on:

```toml
enabled = ["autosave"]
trusted = ["autosave@0.1.0"]
```

No file means no mod is on. A mod's settings are `<id>.toml`: one `key = value` per setting (a choice is written
as its option's text). A missing file or a bad value gives the declared default.

## A native mod, step by step

The template is `examples/mods/template`. The worked example is `examples/mods/monthly_report`: a settings page and
one hook that writes a line to the log each simulated month. The examples build and test with the workspace but
are not linked into the game; `mods/` holds only the official mods.

### 1. Copy the template

```sh
cp -r examples/mods/template mods/my_mod
```

Rename the package in `mods/my_mod/Cargo.toml`, set its only dependency to
`avenue-mod-api = { path = "../../crates/mod-api" }` (one level less deep than in `examples/mods/`), and add `"mods/my_mod"`
to `members` in the root `Cargo.toml`.

### 2. The manifest (`mod.toml`)

```toml
id = "my_mod"                # stable: [a-z0-9][a-z0-9_.-]*, at most 64 characters
name = "My Mod"
version = "0.1.0"            # semver
authors = ["you"]
description = "One line for the Mods screen."
api = "0.1"                  # the mod-api line the mod was written for
kind = "native"              # "native", "wasm" or "content"

[native]                     # native only: the tag must equal the game build (avenue's CARGO_PKG_VERSION)
build = "0.0.1"

[dependencies]               # optional: other mods, id = version requirement; dependencies load first
# better_roads = "^1"

# [dependencies.community_fixes]   # the table form also pins settings of the dependency while this mod is on
# version = "^0.1"
# settings = { some_fix = true }

[load]                       # optional: ordering without a dependency
# after = ["better_roads"]
# before = []
# priority = 0               # ties: lower first, then by id

# conflicts = ["other_mod"]  # optional: never both
```

Unknown fields are errors. A broken manifest shows up on the Mods screen with its reason and the game still
starts.

Turning a mod on turns on its dependencies that are installed in a version it accepts (the Mods screen and a live
enable do it; a launcher that writes `choices.toml` itself does the same with `av_mods::dependency_closure`).
Turning a dependency off turns its dependents off: their choice stays on and their row says what they need.

The table form pins settings: while the mod is on, each listed setting of the dependency reads the pinned value,
whatever the player saved; the player's value stays in the settings file and comes back when the mod goes off. A
pinned key the dependency's `[settings.*]` does not declare, or a value of another kind, out of range or not one of
the options, is a manifest error of the mod that pins. Two mods may pin one setting only to the same value: the one
later in the load order that pins another value is not loaded, and its row names the earlier one. A pinned setting
cannot be edited on the settings page. The host exposes the pins (`Mods::pins_of`: setting -> value and the mods
that pin it; `LoadPlan::pins` from `resolve` without loading) and the values the dependency reads
(`Mods::effective_settings`), so a settings page can show the lock.

### 3. The mod, its hooks and its settings

A mod implements `Hooks` (`Send + Sync`, every method takes `&self`, so state lives in atomics or behind a lock).
`register` is called once at load: it says which hooks the mod wants and declares its settings. The Mods screen
generates the settings page from the declaration; the mod writes no UI.

```rust
use std::sync::atomic::{AtomicU32, Ordering};
use avenue_mod_api::{Hook, Hooks, MonthEvent, Registrar, SettingKind, SettingSpec, SimHost};

#[derive(Default)]
pub struct MyMod {
    months: AtomicU32,
}

impl Hooks for MyMod {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.setting(SettingSpec {
            key: "prefix",
            label: "Line prefix",
            kind: SettingKind::Text { default: "Month" },
        });
    }

    fn month(&self, host: &mut dyn SimHost, e: &mut MonthEvent) {
        let n = self.months.fetch_add(1, Ordering::Relaxed) + 1;
        host.log(&format!("month {n}: {}/{}", e.date.month, e.date.year));
    }
}

avenue_mod_api::export!(MyMod);   // in src/lib.rs: the entry point the game links
```

Setting kinds: `Bool`, `Int { min, max }`, `Float { min, max }`, `Choice { options }` (a dropdown) and `Text`. A mod
reads its own settings with `host.setting("key")` at each call, so an edit on the page applies at once; a mod
that caches them subscribes to `Hook::SettingsChanged`.

A hook panic or an overrun does not stop the game: the host throttles the mod (its notices run every 2nd, then
every 4th step) and then switches it off for the session, with a message that names the mod. The original's
answer stands where a hook was cut.

### Translating a mod (`locales/`)

`mod.toml` holds the English texts. Put the translations in `locales/<tag>.toml` next to it (`en`, `pt-BR`, `es`, `de`,
`ru`, `zh-CN`, any locale tag): the file name is the language. Every part is optional; what a file leaves out stays
English.

```toml
[mod]
name = "Salvamento automático"      # the mod's name
summary = "Salva a cidade a cada poucos meses."   # replaces `description` in the Mods screen and the launcher

[settings.interval_months]          # one table per translated setting; the key must be declared in mod.toml
label = "Meses entre salvamentos"
description = "Quantos meses passam entre dois salvamentos."

[settings.style]
choices = ["curto", "longo"]        # a choice setting only: one text per entry of `options`, in the same order
```

The game applies the files when it opens the mod: a `.citymod` carries them as `locales/<tag>.toml` entries (`mod pack`
includes the folder), and a mod linked into the game has them compiled in. An unknown field, a setting `mod.toml` does
not declare, `choices` with another count than `options` (or on a setting that is not a choice), a text over its length
(128 characters for a name, label or option, 512 for a summary or description) or a file name that is not a locale tag
is an error: the mod is refused and the problem is shown on the Mods screen, and `mod check` reports it. The values a
settings file keeps (an option's value, a key) are never translated. A translation of the same tag written inline in
`mod.toml` (`label = { "pt-BR" = "..." }`) is replaced by the locale file's.

### 4. The hooks

A hook only gets the event and a host. The host is valid for the length of the call and splits by thread:

- `SimView` reads the world (date, funds, residential population, city cells, the zone at a cell, the mod's own
  setting and attachment).
- `SimHost: SimView` is what the sim-thread hooks get. It also queues a `Command` (`Deposit`/`Withdraw(Money)`,
  `Set/ClearAttachment`, `System{..}`), draws from the mod's own random generator, logs and starts a job
  (`spawn_job`). The site applies the queued commands in order when the hook returns; a mod never mutates the
  game's objects.
- `DrawHost` (the draw hooks): the car buffer and the log.
- `JobHost` (a worker `job`): its input and output only.

Each hook has a kind. A notice returns nothing. A cancellable hook returns a `Flow`. A replacement returns an
`Option` and the first mod (in load order) that answers `Some` wins. A collection appends to a buffer.

The hooks the game calls, and where each site is:

| hook | kind | site |
|---|---|---|
| `tick` | notice | `av-ui/src/simulator.rs` `on_tick`, after `simulate_agents`; also runs jobs and systems |
| `month` | notice | `simulate_time_passage`, after the month message |
| `vehicle_spawn` | cancellable | `traffic_automata.rs` `maybe_spawn_automaton`; `Cancel` skips the spawn |
| `vehicle_path` | replacement | `choose_random_path`; `Some(key)` takes that path when the tile has it |
| `vehicle_keep_alive` | cancellable | `should_keep_alive` (lifespan), `recall_automaton_from_network` (recall) and the frustum cull in `do_animation_tick` (offscreen); `Cancel` keeps the vehicle |
| `vehicle_despawn` | notice | `remove_automaton` |
| `traffic_network` | notice | `handle_post_city_init`, and a dirty flag set when a network occupant is added or removed, sent at the next frame |
| `traffic_frame`, `traffic_draw` | collection | `do_animation_tick`, before the base tick; `seconds = 0` while paused |
| `commute_trip` | notice | `av-sim/src/path_finder.rs`, when a search ends with a found trip |
| `trip_goal_cost` | replacement | `do_successful_trip`, after the trip length is set |
| `edge_density` | replacement | `traffic_simulator.rs` `get_traffic_edge_density` |
| `settings_changed`, `job_done`, `system_step` | notice | inside `av-mods` |
| `ui_action` | notice | `avenue/src/mod_world/ui.rs`, a click on a mod's toolbar button, panel control, tab or close button (after `Mods::ui_input` updated the element); `mod_world/input.rs` `decide_key`, a registered key binding whose key no `key` hook cancelled |

`day_ready`, `place_lot`, `script_command`, `system_agent` and `system_message` exist in the API but have no
site yet: a mod can subscribe to them and nothing runs.

What a hook may read of the city and ask the game to build, each behind its capability, and where the game does
it:

| read or command | capability | site |
|---|---|---|
| `cells`, `hovered_cell`, `resource_loaded`, `plugin_file_loaded` | `sim-read` | `avenue/src/mod_world/build.rs`, through the zone manager, the lot manager, the traffic network map, the 3D view's terrain pick and the resource manager |
| `Command::DragNetwork` | `networks` | `mod_world/build.rs` `drag_network`: the game's network tool, priced by a trial placement and paid before it builds |
| `Command::PlaceZoneCells` | `sim-write` | `mod_world/build.rs` `place_zone_cells`: the zone manager's placement, charged as a zoning drag |
| `Command::SetSunPath` | `shaders` | `mod_world/visuals.rs` `free_camera_frame`: the sun of the frame block and of the shadow map |

Mod shaders read each draw's class (`avenue_draw_class()`). Only while a mod shader set is installed in live play
does the game tag its draws: `sc43_d_render.rs` `draw_static_view` (building), `draw_dynamic_view` (dynamic),
`update_view_object_list` for list 2 (terrain) and `draw_model` (flora or ground cover, for flora models), and
`ste_overlay_manager.rs` the game's own shadows (game shadow). Otherwise `graphic::wgpu_driver::tag_draws` answers
`None` and nothing is tagged.

`edge_density` is asked per (entry, exit) pair: the site asks the 16 pairs and keeps the original's value for a
pair answered `None`.

Hooks of the sim thread run on the thread that owns the simulator, in load order. The draw hooks run on the
thread that runs `DoAnimationTick`, which is the same main thread today. `traffic_draw` fills a per-frame
buffer; drawing those cars in the renderer is still to do, so a mod's cars are not on screen yet.

### 5. Attachments

An attachment is a mod's own data on the city, a lot or an occupant:

```rust
static LAST_POP: AttachmentType<u32> = AttachmentType::new("my_mod", "last_pop", Codec::U32);
// register: r.attachment(&LAST_POP);
// in a hook: LAST_POP.get(host, Holder::City) / LAST_POP.set(host, Holder::City, pop)
```

They are kept in memory for the session. Writing them into the city save is still to do, and it will add no
bytes when there is no record, so saves stay byte-identical to the original's.

### 6. Put it in the game

Add one line to `crates/mods/Cargo.toml`. Its build script turns the dependencies under `mods/` into
`mods::linked()`, the list of `av_mods::Linked` that `avenue::mod_boot` hands to `Mods::load`:

```toml
[dependencies]
my_mod = { path = "../../mods/my_mod" }
```

### 7. Build and test

```sh
cargo test -p my_mod
cargo test -p mods              # the game's list: valid manifests, unique ids
cargo run --release --bin avenue   # the game
```

To test a mod through the sites, build a `Mods` from the linked entry on temporary folders, install a `site::Session`
and call the site; `examples/mods/monthly_report/src/tests.rs` drives a mod's hooks directly with a fake host.

### 8. Enable it

Open the Play Options dialog (in the region or in a city) and click **Mods**, beside Credits. Turn the mod on.
The choice is saved to `choices.toml` at once and mods are loaded at boot, so restart the game. The row then says
"running" with its time per step, and **Settings** opens the generated page, where edits apply at once. A mod that
is cut or disabled shows its reason on its row.

`Host::log` lines go to the game's standard error as `[mod my_mod] ...` and are kept for the Mods screen.

## Community fixes

`mods/community_fixes` is the switch of the community fixes: deliberate fixes of bugs of the original game. Like
every mod it is off by default, and with it off every fix is off, so the game is the original. Turned on, every fix
of a bug of the original is on, and its settings page has one setting per fix to keep the original's behaviour for
one bug; the two changes that are not bug fixes (`b0424_network_tool_keys`, `b0425_adaptive_terrain_split`) start
off. Another mod can turn fixes on by pinning these settings (`[dependencies.community_fixes] settings = { ... }`). The mod has no hooks: the game reads whether it runs and its settings (`avenue::community_fixes_mod`) at boot
and on every frame, and stores the chosen fixes in `framework::community_fixes`, which each fix site reads
(`community_fixes::on(Fix::B0427)`). The mod decides in every mode. Automated runs (the differential scenarios, the
e2e harness, the crawler) get empty mod folders of their own, so they run the original unless the run turns the mod
on: an e2e test writes, before the game boots (`av_e2e::child::before_boot`), a settings folder named by
`AVENUE_MODS_SETTINGS` with

```toml
# choices.toml
enabled = ["community_fixes"]
trusted = ["community_fixes@0.1.0"]
```

and, to choose single fixes, `community_fixes.toml` with one boolean per setting below (a missing key takes its
default):

```toml
b0427_space_port_cap_relief = true
b0409_rail_level_jumping = false
```

| setting | what it changes |
|---|---|
| `b0401_no_commute_loop` | Commuters no longer search past the map corner, so trips between the north and west neighbours no longer loop forever. |
| `b0402_port_upgrade_effects` | An airport or seaport upgrade removes the old stage's demand effect, so airport jobs and seaport cap relief no longer drift. |
| `b0406_lot_side_scores` | New commercial buildings also weigh the networks beside a lot (the original checks the rail weight only). |
| `b0407_region_thumbnail_rows` | The region view's picture of a large city draws all of its terrain rows. |
| `b0409_rail_level_jumping` | Trains, freight trains, light rail and monorail no longer jump between levels where tracks cross at different heights. Takes full effect once the city is reloaded. |
| `b0410_funding_slider` | Civic funding no longer drifts each month when a building type's cost changes while buildings of it exist. |
| `b0411_phantom_budget_items` | Budget lines of buildings from removed plugins are removed each month. |
| `b0414_trip_capacity_wealth` | Each wealth level's jobs are compared with its own capacity, so medium and high wealth capacity is always set. |
| `b0420_fast_plugin_loading` | Only plugin files are opened, recognised by their extension and header, instead of scanning whole files. |
| `b0422_carpool_incentive` | The Carpool Incentive ordinance changes how sims travel (the original only charges for it). |
| `b0423_simdate_cheat` | The SimDate cheat sets the date typed (the original sets the day after). |
| `b0424_network_tool_keys` | Control Y: monorail, Control E: dirt road, Shift E: one-way road, Alt E: ground highway; a key you bound yourself is kept. Off by default. |
| `b0425_adaptive_terrain_split` | Each terrain cell is split along the diagonal with the smaller height difference. Off by default. |
| `b0426_opera_house_capacity` | The Opera House counts with a school capacity of 25000 instead of 1200, so it no longer lowers education in a large city. |
| `b0427_space_port_cap_relief` | The Space Port raises the high-tech industry cap. The relief follows the Space Ports in the city and is never saved, so turning it on or off also fixes an existing city. |
| `b0428_left_hand_rail_paths` | With left-hand drive, rail paths are mirrored like road paths. |
| `b0429_bridge_ferry_indicator` | The bridge dialog says a bridge suits ferries when ferries can really pass under it. |
| `b0430_seaport_trip_factors` | A seaport trip gives 20 of industrial and 2 of commercial cap relief (the original swaps them). |
| `b0431_all_styles` | With 'Build all styles at once', growth uses every active style, not only the current year's. |
| `b0434_bat_night_textures` | Custom buildings show the night textures kept in their own files. |
| `b0435_tab_steps_once` | In the intersection tool, one Tab press moves to the next piece once. |
| `b0436_bridge_obstruction_value` | A bridge piece blocks ships only when its 'Bridge Obstruction' property is true (the original: whenever it has the property). |
| `b0561_bridge_abutments` | A bridge drag that ends on the far bank's first dry tile builds the bridge (the original needs one tile more), with the far abutment on the shore like the near one; a network right behind the far bank no longer blocks it. Same as NAM's BridgeShoreAbutment and BridgeFarAbutmentClearance. |
| `b0576_viewport_accidents` | On a screen larger than 1024x768, accidents are as frequent as on that screen. |
| `b0579_missing_menu_icons` | A build-menu item whose icon is missing shows the missing-thumbnail icon, so the icons after it stay next to their own items. |
| `b0580_duplicate_menu_items` | A building or network that the plugins load twice shows its menu item once (one item per exemplar instance). |
| `b0581_underground_view_holes` | Lots with an overlay texture and no base texture no longer leave a hole in the ground after the underground view. |
| `b0593_rail_rebuild_tunnels` | With `b0409_rail_level_jumping` on, the rail rebuild skips tunnel cells, so trains still go through rail tunnels. |
| `b0601_budget_year_to_date` | After a load, the budget's year-to-date income and expenses are rebuilt from the saved monthly history, so the year-end estimates count the months already played. Nothing new is saved. |
| `b0602_advice_kept_on_load` | The advisors' current advice, which the save already holds, is still active after a load. Nothing new is saved. |

Some fixes are not settings because they cannot change what the game computes or saves (crash guards, the atomic
save, a faster lookup with the same answer); `crates/av-sim/src/community_fixes.rs` lists them with their bug ids.

## The nam mod

`mods/nam` carries the behaviours of the NAM DLL, the native library of the Network Addon Mod, as settings of one
mod. Like `community_fixes` it is off by default (the game is the original) and has no hooks: the game reads whether
it runs and its settings (`avenue::nam_mod`) at boot and on every frame, and stores the chosen features in
`framework::nam`, which each site reads (`nam::on(Feature::N6)`). Turned on, the features the NAM DLL turns on by
default are on, one setting each (the keys are the DLL's own setting names); dirt road access, dual network transit
and parallel bridges are off by default, as in the DLL. Deterministic runs keep every feature off. `nam_dll_version`
is the version reported to NAM's advice scripts (`1.3.1`, the DLL bundled with NAM 50). Features that read data at
load (the rule engine and exemplar patching) apply after a restart.

The manifest depends on `community_fixes` and pins the fixes the DLL contains (`b0401_no_commute_loop`,
`b0409_rail_level_jumping`, `b0561_bridge_abutments`, `b0593_rail_rebuild_tunnels`), so ticking `nam` turns `community_fixes` on with them locked on while `nam` runs.

A setting of a feature the game does not implement yet changes nothing.

## A content mod

1. Make a package `my_content.citymod` in the mods folder: a zip with `mod.toml` (`kind = "content"`) and the
   plugin files (`.dat`, `.sc4lot`, `.sc4desc`, `.sc4model`).
2. Enable it on the Mods screen and restart.

When enabled, its files are registered right after the original's Plugins folders, in load order, so a later mod
overrides an earlier one the way plugins do. What is in the original's `Plugins` folders loads as it always did
and is not managed here.

## Rules

- A mod changes the game only through its hook answers and its queued commands. It cannot reach the simulation's
  objects.
- Never panic on purpose. A panic or an overrun gets the mod throttled and then switched off.
- Keep hooks cheap: each call has a 0.5 ms deadline, and `tick` runs every simulator pass.
- An `ObjRef` is valid for one call.
