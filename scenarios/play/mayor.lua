-- scenarios/play/mayor.lua: the mayor robot's soak cases (scenarios/lua/mayor.lua). A city is
-- played month after month by the robot's brain (crates/sc4test/src/mayor/plan.rs: the town, its
-- trunk road to the region, districts by demand) at the fastest sim speed for a wall-clock budget, to
-- find crashes, panics, leaks and broken saves in the port. Port-side validation: the robot reads
-- sc4test; its decision log becomes the fixed script that compares the binaries
-- (tools/sc4mayor2script.py -> scenarios/diff/).
--
-- Cases: mayor.<base>_<tier>, base `new` (a new small flat Timbuktu tile, founded by the robot)
-- or `tegel` (Berlin/Tegel, a shipped founded city with traffic; the robot works in a cleared
-- box of its south-east corner), tier 1m 2m 10m 60m of wall clock.
-- They are skipped unless `soak` is passed (the default suite stays short):
--   tools/sc4 suite -- mayor.new_1m --exact --jobs 1 --timeout 400 --arg soak
-- Invariants, checked during the run: no panic (the runner's verdict), RSS growth after month 3
-- bounded (rss_growth_mb:, default 1024), save + reload with the same dump every save_years:
-- (default 1) game years, PlaceZone charging exactly its cost, frames reaching the null sink,
-- and the run reaching the tier's minimum game month.
-- Arguments: soak, seed:<n> (default 1), input:cmd|ui, pace:<ms>, speed:slow|medium|fast,
-- seconds:<s> (overrides the tier), mlog:<path>, save_years:<n>, map_every:<months> (the ASCII
-- minimap in the log, default 12), ascii:<path> (the last minimap, default <mlog>.ascii),
-- shots:<m1,m2,...> (sc4test.shot of the town at those months: headless, SC4TEST_GPU=1 for the
-- 3D, the PNGs in the dump directory, kept with --trace DIR), plus the family
-- ones (only:...).
-- In the game window: tools/sc4 game --lua (the sc4game build has the sc4test table; see
-- scenarios/README.md "Mayor robot"); without the table (the plain sc4app) the robot plays blind.

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("family")
use("play")
use("mayor")

-- { name, wall seconds, minimum game months (the run must reach it) }. The minimum is about a
-- third of what the headless kernel reached at max speed (scenarios/README.md, "Mayor robot").
local TIERS = { { "1m", 60, 3 }, { "2m", 120, 6 }, { "10m", 600, 30 }, { "60m", 3600, 180 } }

-- A new city's name. The game window (sc4game: the sc4test table without save_reload_same)
-- plays in the persistent sandbox user directory, whose region keeps every earlier run's
-- "Playville"; LoadCity by name takes the first founded city of that name
-- (cSC4WinRegionScreen::LaunchCity 0x10023b366), so the robot's exit and return loaded an older
-- one (2026-11-18: the date went 2000-03 -> 2007-09). There the city gets a name of its own.
local function new_city_name()
  if port_has("save_reload_same") then return end
  local w = port("wall")
  if type(w) ~= "number" then return end
  call("SetCityName", "Mayor" .. math.mod(math.floor(w), 100000000))
end

local BASES = {
  new = { open = function()
    local ok = play_new_city(argval("region", "Timbuktu"), argval("size", "small"))
    if ok then new_city_name() end
    return ok
  end, opts = {} },
  -- Berlin/Tegel: a shipped founded city that keeps its people and traffic (London/Kensington
  -- empties by month 5, B0297, so it soaks nothing). The robot clears a box in its south-east
  -- corner (urban renewal) and its brain plans only there, hanging the town on the city's own
  -- roads (they reach the region already).
  tegel = {
    open = function() return play_open_city("Berlin", "Tegel") end,
    box = function()
      local w, h = city_size()
      local ox, oz = w - 46, h - 26
      local c = { ox - 4, oz - 1, w - 1, oz + 22 }
      return { clear = c, area = c }
    end,
  },
}

local cases = {}
local order = { "new", "tegel" }
local b = 1
while order[b] do
  local base = order[b]
  local t = 1
  while TIERS[t] do
    local tier = TIERS[t]
    table.insert(cases, { name = base .. "_" .. tier[1], base = base, seconds = tier[2], min_months = tier[3], explore_all = tier[1] == "60m" })
    t = t + 1
  end
  b = b + 1
end

local function run(c)
  local o = BASES[c.base].opts or BASES[c.base].box()
  local opts = { seed = argnum("seed", 1), clear = o.clear, area = o.area }
  if c.base == "new" then
    opts.base = "new:" .. argval("region", "Timbuktu") .. ":" .. argval("size", "small")
  else
    opts.base = "city:Berlin:Tegel"
  end
  mayor_begin(opts)
  local seconds = argnum("seconds", c.seconds)
  local min_months = c.min_months
  if argval("seconds") then min_months = nil end
  mayor_play({ seconds = seconds, min_months = min_months, save_every = 12 * argnum("save_years", 1), explore_all = c.explore_all })
end

local i = 1
while cases[i] do
  local c = cases[i]
  c.run = function(k)
    if not argval("soak") then return skip("soak case: pass soak (scenarios/play/mayor.lua)") end
    run(k)
  end
  i = i + 1
end

main(function()
  run_family("mayor", cases, {
    open = function(k)
      if not argval("soak") then return true end
      return BASES[k.base].open()
    end,
  })
end)
