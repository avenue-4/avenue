# Scenario fixtures

`big_city.lua` is a generator, not a test: it builds and saves a big city on the ORIGINAL game, and the e2e tests load
the saved `.sc4` as a fixture. `scenarios/port_skips.txt` keeps the port's scenario suite from running it.

The saves (`E2E-Big-City-*.sc4` and their `.result.txt`) are written by the retail game and are not part of the
public source. Without them the e2e tests that load the big city (`Game::load_city_fixture`) and the regress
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
could be placed: rail, avenues, roads), and the mayor-mode level retry (`level:on`) ran the host out of its 4 GB. Both are
off by default; use `terrain:on` / `level:on` only to experiment.

## Produce it

Original only, one process at a time, with the owner's OK (it opens the game window; see `scenarios/README.md`,
"Running"). Keep the temporary user directory or give `export:` so the file survives the run:

```
crates/oracle/e2e/run.py --script $PWD/scenarios/fixtures/big_city.lua --regions London,Timbuktu \
  --args "export:$PWD/fixtures/E2E-Big-City.sc4" --out /tmp/bigcity --timeout 7200
```

The result file (`/tmp/bigcity/result.txt`) has the `SUMMARY` notes (date, population, funds, lots per class, power and
water, building and network counts), one every 12 months. Arguments: `years:<n>` (10; `0` builds and saves only),
`terrain:on`, `size:medium`, `minpop:<n>`, `name:<city name>`, `verify:on`, `reload:<months>` (see the head of the
script). A fast check of the build without the years: `years:0`.

## One process cannot run 10 years: chain them

The original's process footprint passes the 4 GB memory guard after one to four game years of the big city (a leak in
the game or in the host; reloading the city inside the process does not free it). So each process plays a year and saves,
and the next one continues from that file with fresh memory:

```
OUT=$PWD/fixtures
RUN="crates/oracle/e2e/run.py --script $PWD/scenarios/fixtures/big_city.lua --regions London,Timbuktu --timeout 7200"
$RUN --args "years:1 export:$OUT/year01.sc4" --out /tmp/bigcity-y01            # builds, plays year 1, saves
for y in 02 03 04 05 06 07 08 09 10; do
  prev=$(printf "%02d" $((10#$y - 1)))
  $RUN --args "continue:$OUT/year$prev.sc4 years:1 export:$OUT/year$y.sc4" --out /tmp/bigcity-y$y || break
done
cp $OUT/year10.sc4 $OUT/E2E-Big-City.sc4                                       # the fixture
```

`continue:<file>` copies the file to the run's `Regions/Timbuktu/City - E2E Big City.sc4`, rebuilds the region screen
(another region and back), opens the city by name, pauses at once with popups on for a few frames (the simulators need
that), skips the build cases and plays `years` more. Paths must not contain spaces. Look at each `result.txt` (`done`,
the `SUMMARY` notes) before feeding its file to the next step. The copied city sits beside the region's own unfounded
"New City" tile at the same position; the city is opened by name, which should not care. If `LoadCity` takes the wrong
one, case `00_continue` fails.

## Where the file lands

The dylib redirects the game's Documents to a temporary directory that `run.py` deletes after the run (unless `--keep`).
The game writes `<tmp>/Documents/SimCity 4/Regions/Timbuktu/City - E2E Big City.sc4` (`SaveCity`); the scenario copies it
to the `export:` path. Commit or store that copy where the tests look for fixtures; do not edit it.

## Use in tests

A test must never open the stored file in place: the game rewrites a city it loads and saves. Copy it first:

1. make a temporary user directory and copy the region folder in (`Regions/Timbuktu/`);
2. copy the fixture to `Regions/Timbuktu/City - E2E Big City.sc4` there;
3. start the game on that directory, open the region and load the city by name (`LoadCity "E2E Big City" any`).

`Game::load_city_from_data` / `stage_city` in `crates/sc4e2e` do steps 1 and 2 for a file from the game data.
