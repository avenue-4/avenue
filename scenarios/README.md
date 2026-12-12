# Lua scenarios

Each scenario is a Lua 5.0 file that drives the game through its own test-script switch, `-LuaScript:<file> [args]`,
and the game's script server. It uses only `sc4app.*` (one function per registered command), `coroutine.yield`
(one frame), `arg`, `io`/`os`, plus the shared prelude, so the same file also runs unchanged in SimCity 4 Deluxe,
which is how the reference recordings in `recordings/` were made. Checks that need Avenue's test hooks go through the
optional `sc4test` table, under `if sc4test then ... end`.

```
lua/prelude.lua     frames, wait_cmd, days/months, expect, case, main/finish, city helpers, result file
lua/family.lua      run_family: N generated cases with a reset between them (use("family"))
lua/mock_host.lua   a fake script server for stock Lua 5.0 (checks control flow only)
play/  regress/  ui/   gameplay, regression and UI scenarios
diff/               scenarios whose values are compared with the reference recordings
golden/             pixels and sound: sc4test.shot(name) and the PCM taps
gen/                generated families: networks, zones, tools, lots, and city (staged cities played for years)
play/cities.lua     the shipped founded cities (London, Berlin) played for years, extended
lua/play.lua        gameplay steps (roads, zones, lots by catalog name, finance), budget guard, monthly
                    snapshot, stage-table runner, pairwise cover (use("play"))
lua/catalog.lua     GENERATED: ploppable lots and ordinances from the .dat files
crawl/ui.lua        the UI crawler's cases (paths:<file> out:<dir>)
lua/ui.lua          the crawler's actions: player input by window id through sc4test.click/key/map_click
port_skips.txt      cases the runner skips, each with the bug it waits for
```

Every scenario needs your own copy of the game (see the main README for where Avenue looks for it). Without game
data (or in a debug build) the suite is reported as one ignored test.

## Running

The whole switch and its arguments are ONE argv element. Arguments are `key:value` tokens separated by spaces. In
the switch, `'` becomes `"`, so a path with spaces is quoted with `'`.

One scenario in the game (repository root):

```
AVENUE_BACKGROUND=1 AVENUE_MUTE=1 AVENUE_SECONDS=600 \
  cargo run --release -- "-LuaScript:$PWD/scenarios/play/road_zone_grow.lua result:/tmp/rzg.txt"
```

The whole suite through the test kernel (`crates/av-test`, `tests/scenarios.rs`):

```
AVENUE_BACKGROUND=1 AVENUE_MUTE=1 cargo test --release -p av-test --test scenarios -- --limit 5
```

It lists each family, runs every case in a worker process of its own that boots the game (~1 s; `--worker-items N`
reuses a worker, order-dependent), turns the result lines into libtest lines and skips the cases `port_skips.txt`
names (game bugs already filed; a case of a whole script runs with it and only its verdict becomes the skip;
`AVENUE_NO_SKIP=1` fails on them instead). `--arg key:value` passes a token to every script; a FILTER keeps cases or
files; `--exact`, `--jobs K`, `--timeout SECS` and `--trace DIR` work as the runner's header in
`crates/av-test/src/runner.rs` describes.

Without the game (control flow only): `lua mock_host.lua <abs scenario path> [key:value ...]` with a stock Lua
5.0, e.g. one built from `crates/lua50-sys/lua-5.0`.

Arguments understood by every scenario:

| key | meaning |
|---|---|
| `result:<path>` | result file (else `$SC4LUA_RESULT`, else `<script>.result`); `append` appends |
| `prelude:<path>` | the prelude, when the script is not in `scenarios/<dir>/` |
| `only:<text>` | run only the cases whose name contains `<text>` |
| `timescale:<f>` | multiply every wall-clock timeout |
| `load_timeout:<s>` `settle:<frames>` | city/region load wait (300 s) and frames after it (30) |
| `popups:on` | keep modal popups (by default `SetPopupModalDialogsEnabled false` first) |
| `noexit` | `finish()` does not call `os.exit` |

Families (`gen/`) also take `list` (write the case names only), `from:<i>` `limit:<n>` (sharding),
`reset:each|once`, `base:new` (an unfounded tile: `LoadCity "" small empty`; `region:` `size:`) or
`base:<Region>/<City>` (a founded city, e.g. `base:London/Kensington`).

## Staged cities (gameplay)

`gen/city.lua` plays a new small Timbuktu tile the way a person does: a stage table (month, optional condition on
the last snapshot, steps) composed from one canonical playthrough; the variants change one value per axis (zone
order, power, water, services, density, money) and the case list is a greedy pairwise cover of the axes.
`play/cities.lua` does the same on the shipped founded cities. Every month the runner dumps (`sc4test.dump`), reads
the block back and writes `value <case>.snap.mNN.<field>` lines (population, funds, budget, RCI demand, power/water,
crime, land value, lots by zone class and state); every step writes `value <case>.s.<stage>.<step> <status> ...`.
The end of a plan checks what a player expects (people, lots, power, water, solvency).

Solvent plans run a budget guard (bond, then deposit through `sc4test.bond`/`sc4test.deposit`, logged as `guard.*`
values); the `broke_*` cases have none. Taxes, ordinances and department funding go through
`sc4test.set_tax`/`set_ordinance`/`set_funding` (the game has no command for them).

Exact values: the cases with a reference recording (`recordings/scenarios/<case>/`) compare EVERY `value` line with
it: the same keys on both sides, each value exact, or within the recorded range where two reference runs differ
(`range`/`vary`/`optional` lines). A case without a recording only gets a note. The simulation scripts
`diff/sim_d*.lua` and `diff/hunt_*.lua` gate the same way, by name: `original_gate({ "<case>", ... })` (prelude)
makes each named case compare its values with its recording right after its body and fail on a difference or a
missing recording; the comment above the call says why the other cases are dump-only.

## Mayor robot (soak)

`lua/mayor.lua` plays a city like a person, month after month, for a wall-clock budget, to find crashes, panics,
leaks and broken saves; `play/mayor.lua` holds its cases (`mayor.<new|tegel>_<1m|2m|10m|60m>`, skipped unless
`soak` is passed). Its brain is Rust (`crates/av-test/src/mayor`: `mind.rs` the mind map, `plan.rs` the plan and the
rules, `route.rs` A*, `read.rs` the city read through the game's interfaces, `bind.rs` the `sc4test.mayor_*`
entries); the Lua is the hands. Every month the brain re-reads the city and answers an ordered list of actions with
their causes: the trunk road to a neighbour, connections, road access, power, water, the next block of a class whose
demand is over its threshold, services by coverage, parks, traffic and taxes. Unit tests on synthetic maps:
`cargo test -p av-test --lib mayor`.

Every decision is one line of the decision log (`mlog:<path>`, default `<result>.mayor.log`):
`D <month> <date> <action> <args> | <cause>`; `K` lines carry the month's metrics, `A` lines an ASCII minimap every
`map_every:` months, `B` lines the brain's notes. Invariants during the run: no panic, RSS growth after month 3 below
`rss_growth_mb:` (1024), save + reload with the same dump every `save_years:` (1), PlaceZone charging its cost,
frames reaching the null render sink, the tier's minimum game month reached. Every `explore_every:` months (2) one or
two entries of the `EXPLORE` table (taxes, funding, ordinances, bonds, disasters, transit, query, data views,
advisors, camera, save, exit and return, ...) run; `input:ui` does each action through the UI the way a player
does.

Run it with the wall clock (the deterministic mode's arena never frees, so its RSS says nothing about leaks):

```
SC4TEST_WALLCLOCK=1 cargo test --release -p av-test --test scenarios -- mayor.new_1m --exact --jobs 1 \
  --timeout 400 --arg soak --arg mlog:/tmp/new_1m.log      # also new_2m, new_10m (--timeout 900), tegel_*, *_60m (4000)
```

## Result file

One record per line, flushed as written, fields separated by one space (names have no spaces):

```
family <name> <n>            a generated family and its case count
case <name>                  (list mode) a case that exists
start <case>                 a case begins
value <case>.<key> <v>       a measured value (outside a case: value <key> <v>)
note <text>
fail <case> <line> <msg>     a failed expect or a Lua error; <case> is "-" outside any case
skip <case> <reason>
ok <case>
done <ok> <fail> <skip>      finish() ran; the process exits with 1 if any case failed
```

A case's verdict is `ok`, `skip`, or one or more `fail` lines. A `start` without a verdict means the process
crashed or hung there; a file without `done` means the script did not finish.

## Writing a scenario

```lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

main(function()
  case("play.example", function()
    if not open_region("London") then return end
    if not enter_city("Kensington", "any") then return end
    must("SimSpeedPause")
    costed("PlaceZone", 1, 30, 30, 33, 33)          -- status 0, cost; port: funds delta == cost
    expect((count("Building", 30, 30, 33, 33) or 0) == 0, "no building yet")
    if sc4test then expect_eq(port("cell", 31, 31), "zone") end
    leave_city()
  end)
end)
```

Lua 5.0 only: no `#`, no `%` operator (use `math.mod`), no hex literals (`tonumber("02000002", 16)`), no
`string.match`/`gmatch`/`select`, `unpack(t)` takes one argument, varargs are the implicit `arg` table. Do not
yield inside `pcall`; `case` and `main` already run their body in a coroutine and turn errors into `fail` lines.
Read `arg` only through the prelude (`argval`): the game's `arg` answers for the thread that reads it.

## The `sc4test` contract

`funds()`, `tax(i)`, `set_tax(i, rate)`, `deposit(n)`, `bond(n) -> ok, borrowed`,
`set_funding(dept, fraction)`, `ordinance(id) -> available, on`, `set_ordinance(id, on)`,
`dump([path]) -> ok, numbered path` (`dump-NNN.txt`, and `path` too when given),
`save_reload_same() -> bool, msg`, `cell(x, z) -> kind, detail` (`"network"` + type name, `"zone"` + zone id,
`"building"` + occupant count, `"empty"`, in that priority), `power(x, z) -> powered, wired` (0/1),
`tool() -> class name or nil`, `lot_ids() -> {id, ...}`, `not_ported() -> number`, `binary` (`"port"`). Every
missing entry makes its check a no-op. Without a city `funds`/`dump`/`cell` answer `nil, "no city"`.

`platform_mode() -> "mac" | "win32"`: the release the run behaves like (`framework::platform_mode`). It is `"win32"`
when the runner gets `--win32-parity` (it starts every worker with `AVENUE_WIN32_PARITY=1`) or inherits that
variable, and `"mac"` otherwise. Win32 parity changes the C library's `rand()` and `RAND_MAX` in live play only; a
deterministic run (every suite here) keeps the test generator, so `diff` gives the same results in both modes.

## Reference recordings

`recordings/scenarios/<case>/` (`crates/av-test/src/recording/`) holds what a scenario produced in SimCity 4 Deluxe:
`key.toml` (sha256 of the script, prelude, every `use()` library, the argument line and the fixture), `steps.txt`,
`result.txt`, `dump-NNN.txt`, `values.txt` and `unstable.txt`; paths are normalised to `<out>`/`<repo>`/`<user>`.
Pictures and sound are not in git; `recordings/outside-git.tsv` lists them with their sha256. Status per case:
`cargo test --release -p av-test --test scenarios -- --list-recordings [FILTER]` (fresh, stale with reasons,
missing, imported).
