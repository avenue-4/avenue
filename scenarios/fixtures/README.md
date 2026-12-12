# Scenario fixtures

`big_city.lua` is a generator, not a test: it builds, plays and saves a big city, and the e2e tests load the saved
`.sc4` as a fixture. `scenarios/port_skips.txt` keeps the scenario suite from running it.

The saves (`E2E-Big-City-*.sc4` and their `.result.txt`) were written by SimCity 4 Deluxe running `big_city.lua`.
Without them the e2e tests that load the big city (`Game::load_city_fixture`) and the regress
scenarios that open it (`MG.load_big`) are skipped, not failed.

## What the city contains

"E2E Big City", a new tile of the Timbuktu region (a large tile, a medium one if there is no large one; the plan uses
the 128x128 cells both have), founded, played for about 10 game years at the fastest speed.

- Terrain: the natural tile as it is (see "Terrain" below); `terrain:on` adds God-mode brushes (flatten, hill, lake and
  canal), which are known to break the road grid.
- Transport: a 13 x 13 road grid, two avenues, streets, a one-way pair, a highway along x = 125, rail along x = 4 with
  passenger and freight stations, bus stops, subway under both avenues with stations, a road to the south edge (a bridge only where the tile has water),
  roads, rail and highway reaching the tile edge (the highway only to z = 48).
- Zones: R, C and I at low/medium/high (industry has medium and high-tech zones), farms, a landfill zone.
- Utilities: coal, natural gas and wind plants in a separate strip joined by a feeder line, a power line down every
  block column, pipes under every road, pumps, towers, a treatment plant, waste-to-energy, recycling.
- Services: police (kiosk, three precincts), jail, fire, clinic, hospital, elementary and high schools, libraries,
  college, parks, plaza, a museum.
- Money: one bond, taxes set per class (9..11 %, farms 7 %), seven ordinances, funds kept above 30 M the whole run.

The block map and every coordinate are at the top of `big_city.lua`.

## Terrain

The medium Timbuktu tile (a large one does not exist there) has terrain the road tools refuse, with the terrain brushes off
(the runs of 2026-11-30): the highway south of z = 48, road x = 96 south of z = 72, road x = 104 south of z = 64,
the streets and roads of the south-east (x >= 88 at z = 80, 88, 96, 104), the strip road z = 72 east of x = 96, and a
landfill zone at x 108..122, z 73..83. The grid is cut to fit: those pieces are not asked for, so a default run
places everything it asks for. With `terrain:on` the chained level brush made it worse (nothing south of z = 72 to 80
could be placed: rail, avenues, roads), and the mayor-mode level retry (`level:on`) ran out of memory. Both are
off by default; use `terrain:on` / `level:on` only to experiment.

## Produce it

`big_city.lua` runs like any scenario (`scenarios/README.md`, "Running"); the stored saves were made by running it in
SimCity 4 Deluxe. The result file has the `SUMMARY` notes (date, population, funds, lots per class, power and water,
building and network counts), one every 12 months. Arguments: `years:<n>` (10; `0` builds and saves only),
`terrain:on`, `size:medium`, `minpop:<n>`, `name:<city name>`, `verify:on`, `reload:<months>`, `export:<path>` (where
the saved city is copied) and `continue:<file>` (go on from a saved city, so a long run can be split into one process
per game year); see the head of the script. A fast check of the build without the years: `years:0`.

## Use in tests

A test must never open the stored file in place: the game rewrites a city it loads and saves. Copy it first:

1. make a temporary user directory and copy the region folder in (`Regions/Timbuktu/`);
2. copy the fixture to `Regions/Timbuktu/City - E2E Big City.sc4` there;
3. start the game on that directory, open the region and load the city by name (`LoadCity "E2E Big City" any`).

`Game::load_city_from_data` / `stage_city` in `crates/av-e2e` do steps 1 and 2 for a file from the game data.
