# av-e2e

Rust end-to-end tests of the game, like Flutter's `integration_test`: a `#[test]` boots the
**real game in-process, headless** (the `av-test` kernel: null GPU, virtual clock, no window) and
plays it as a player does. Input goes through the platform path (winit events -> av-win hit test ->
menus, catalogs, view input controls); assertions are Rust. The Lua scenarios (`scenarios/`) stay
the differential runs against the original; this crate is the separate Rust system.

## Run

```
tools/sc4 test -p av-e2e                       # all
tools/sc4 test -p av-e2e --test roads road_shapes
SC4E2E_SLOTS=1 SC4E2E_KEEP_LOG=1 tools/sc4 test -p av-e2e --test flow
SC4E2E_CRAWL_DEPTH=3 SC4E2E_CRAWL_CAP=200 tools/sc4 test -p av-e2e --test crawl
```

Each test runs in its **own child process** of the test binary (`src/child.rs`): a panic or global
state never leaks, the parent kills a hung game (`SC4E2E_TIMEOUT_S`, default 900) and prints the
tail of `target/av-e2e/logs/<test>.log` on failure. `SC4E2E_SLOTS` (default 2) limits games at
once (each holds ~1 GB). Without game data a test prints `skip` and passes. A fork server would
replace `child::run` only.

Output: `target/av-e2e/{logs,shots,artifacts,crawl}/`.

## Write a test

```rust
use av_e2e::{e2e_test, ids, Menu, Net};

e2e_test!(
    fn a_street_costs_money(g) {
        g.enter_new_city()?;                      // new tile, founded by commands (fast base)
        g.show_cells(10, 10, 20, 10)?;
        g.pick_net(Net::Street)?;                 // menu route + catalog row click
        let f0 = g.funds()?;
        g.drag_cells(&[(10, 10), (20, 10)])?;     // press, moves, release on cell centres
        g.ensure(g.funds()? < f0, "a street costs money")?;
        g.ensure(g.net_cells_of(Net::Street, av_e2e::read::Area::new(10, 10, 20, 10))?.len() >= 11, "11 pieces")?;
        g.check_invariants()                      // state, second save identical, save -> reload
    }
);
```

API (all on `Game`): `tap(id)`, `tap_path("a/b")`, `tap_text(..)`, `key("ctrl+s")`, `drag`,
`map_click`, `map_drag`, `drag_cells`, `open_menu(Menu)`, `pick(Menu, item)`, `pick_net(Net)`,
`frames(n)`, `wait_until(what, max, pred)`, `ui_tree()`, `windows()`, `current_tool()`,
`funds()`, `date()`, `net_cells(area)`, `lots(area)`, `zones(area)`, `shot(path)`,
`check_state()`, `check_invariants()`; region screen clicks in `region.rs`; window ids, menu
routes and catalog items in `ids.rs`.

**State (`src/state/`).** `g.city()` reads the game's own objects, typed, one module per area:
budget and taxes, ordinances, power, water, pollution and garbage, services, lots/zones/demand,
traffic and land value, neighbours, terrain, disasters, mayor and advisors, simulator. Each area
has a `snapshot` struct (`Debug, Clone, PartialEq`); `g.snapshot()` takes all of them and
`state::Diff::diff(&a, &b)` lists the changed fields by path (`budget.funds: 100 -> 90`). Raw ints
are newtypes/enums (`Zone`, `Wealth`, `TaxGroup`, `SimSpeed`, `OrdinanceId`, `DisasterKind`)
citing the original's constants. `g.setup()` holds the only setters (funds, taxes, ordinances,
departments, disasters, `PlaceNetwork/PlaceZone/PlaceLot/Demolish` commands, `flatten`): use it to
arrange a precondition, never for the step under test.

**Template cities (`src/templates.rs`).** `g.load_template(Template::FlatEmpty | Basic |
Traffic)` opens a city a recipe played once (flattened tile; coal plant + road + R/I zones + water,
12 months; a road grid town, 24 months). They are grown on first use into
`target/av-e2e/templates/<name>/` keyed by the hash of the recipe source, under a file lock, in a
process of their own; the test that needed it then loads the stored file like every later test, so
a test plays the same city whoever grew it (`SC4E2E_REBUILD_TEMPLATES=1` grows it again;
`tests/templates.rs` generates and checks all three).
Helpers: `basic_city()`, `clear_area(area)`, `bulldoze_all()`, `flatten(height)`. A stored
template is staged under its tile's own file name and opened by a later process (`Game::to_region`
first activates another region, since LoadRegion does nothing for the active one and
only the region's Init runs LoadCities).

**Fixtures made by the original.** `g.load_city_fixture(region, src, file_name, city)` copies a
city file of `scenarios/fixtures/` into the temp user dir under the tile's own file name and opens
it; `tests/big_city.rs` loads `E2E-Big-City-10y.sc4` (the original's 10-year city) and checks it
reads back as the original saved it, runs, and survives a save and reload.

**Time (`src/time.rs`).** `run_days(n)`, `run_months(n)`, `run_until(date)` press the fastest
speed (the deterministic mode runs one simulator step per frame), wait on the simulator date and
pause; they return `RunStats` (frames, wall ms, days, `ms_per_month()`). Drawing is off while
they run (`av_view::view3_d_win::set_render_suppressed`: the renderer's draw and compose are
skipped; animation ticks and deferred messages still run); `SC4E2E_DRAW=1` keeps it on.
`tests/time.rs` proves it changes nothing: three months of Kensington with drawing on and off give
the same `g.snapshot()` (`e2e_compare!`, each variant in its own child process).

Measured in release (`tools/sc4 test -p av-e2e --release`, the fastest path; 2026-11-30, Apple
Silicon, two games at once):

| city | drawing | ms per sim month |
|---|---|---|
| new empty tile | off | ~330 |
| Kensington (London, grown) | off | ~2 400 - 2 900 |
| Kensington | on | ~5 100 - 6 000 |
| E2E Big City (the original's 10-year city, pop 18811) | off | ~1 500 - 1 600 |

The whole crate (38 tests) runs in about 6 minutes in release; each test is 5-25 s, the crawl
~3 minutes. Debug build, same machine, for comparison:

| city | drawing | ms per sim month |
|---|---|---|
| new empty tile | off | ~2 800 |
| Kensington (London, grown) | off | ~14 000 - 17 000 |
| Kensington | on | ~38 000 - 42 000 |

So drawing off is about 2.5x faster on a grown city; a 12-month template costs ~3 minutes.

**Dialogs.** A dialog opened by a click runs its loop inside the frame that handled the click, so
the test cannot act until it ends: schedule its input with the click (`tap_then`,
`drag_cells_then`, `input::Script`). A dialog nothing ends fails through the kernel's modal
watchdog with the window tree.

**Citing the original.** A test that asserts a behaviour names the original's function and
address with `original!` (repo rule), as the contract tests do.
