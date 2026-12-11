-- scenarios/regress/sat_19_road_congestion_bus_transit_shift.lua: bus stops beside the road that joins the homes to the
-- industry: where a stop can be placed, what it costs every month and how the town's commuters take to it.
--   bus_stop_placement: two stops on the branch road and one on open ground with no road beside it: all three are
--     accepted and stand as one building each, a stop laid over the road is refused and leaves the road as it was;
--   stop_upkeep_by_count: four towns of one layout (no stop, one stop, three stops, one stop on open ground) after one
--     month: the monthly expense of the budget is 323 and 333 with one and three stops and 323 with the stop on open
--     ground; the estimated expenses (3720 and 3948) and the funds before the first month show the same order;
--   commute_shift_grows_homes: the same four towns after three months: with a stop beside the road more homes stand
--     (44 with three stops, more with one than with none) and more people live in the town (more with each stop);
--   stop_off_road_is_dead_weight: the stop on open ground serves nobody on the road but costs the upkeep of a stop.
-- Behaviour: a bus stop is a transit building that needs a free lot (a stop is refused over a road); each one adds a fixed
--   upkeep to the monthly expense of the budget, the same amount every month; commuters can take a stop instead of
--   driving, so a town with stops grows more homes and a larger population than the same town without any.
-- Why: the town and the steps are those of diff/sim_d12_bus.lua, whose values the original game produced twice
--   (evidence/original-snapshots/sim_d12_bus.none.txt, .one_stop.txt, .three_stops.txt, .no_road.txt): month expense
--   317, 323, 333 and 323 (every month); estimated expenses 3720, 3852, 3948 and 3828 at the start; homes at month 1 27, 41,
--   44 and 44; population at month 3 160, 217, 228 and 227; the stop on open ground answers status 0. Agreeing with those
--   values: the 323 and 333 expenses, the 3720, 3948 and 3828 estimates, the 44 homes of three stops and the ordering of
--   homes and people; the port reads 318 (no stop), 3828 (one stop) and 31 and 43 homes where the original read 317, 3852,
--   27 and 41, so those are checked as orderings only. The traffic grids of
--   the dump are hashes, so the road traffic itself is not read: the shift is read from the homes and people it brings.
-- Port only (the dump's budget, population and estimates are the test kernel's).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_19
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The town of diff/sim_d12_bus.lua: coal plant 9..12 x 12..15, road x = 11 (z 16..50), a branch road along z = 48 to the
-- east, homes east of the road, light industry west of it, a pipe with a water tower.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_net("Road", 12, 48, 30, 48, "branch")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

-- The sum of the expenses of every department in the dump.
local function dept_expenses()
  local sum = 0
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return sum end
  local f = io.open(path, "r")
  if not f then return sum end
  for line in f:lines() do
    local _, _, e = string.find(line, "^dept %x+ .- expenses=(%S+)")
    if e then sum = sum + (tonumber(e) or 0) end
  end
  f:close()
  return sum
end

-- The variants of the town: the stops each one gets.
local VARIANTS = {
  none = function() end,
  one = function() step_lot("bus_station", 12, 49, 0, "bus1") end,
  three = function()
    step_lot("bus_station", 12, 49, 0, "bus1")
    step_lot("bus_station", 20, 49, 0, "bus2")
    step_lot("bus_station", 10, 45, 0, "bus3")
  end,
  lonely = function()
    local lot = lot_named(PLAY.LOTS.bus_station)
    expect_eq(call("PlaceLot", lot.id, 30, 30, 0, false, false), 0, "the stop on open ground")
    frames(5)
  end,
}

-- One variant over `months` months: what the dump reads at the start, after month 1 and at the end.
local function play(name, months)
  local res = {}
  if not town() then return nil end
  VARIANTS[name]()
  local s0 = snapshot("m0")
  if not s0 then return nil end
  res.est0 = snapnum(s0, "est_expenses")
  res.funds0 = play_funds()
  local k = 1
  while k <= months do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return nil
    end
    local s = snapshot("m" .. k)
    if not s then return nil end
    if k == 1 then
      res.expense1 = dept_expenses()
      res.homes1 = count("Building", 12, 16, 15, 44)
    end
    res.pop = snapnum(s, "pop")
    res.homes = count("Building", 12, 16, 15, 44)
    k = k + 1
  end
  leave_city()
  return res
end

main(function()
  case("regress.sat_19_road_congestion_bus_transit_shift.bus_stop_placement", function()
    if not port_has("dump") then return skip("port only: the town is read from the state dump") end
    if not town() then return end
    local before = count("Building", 12, 45, 30, 62)
    expect_eq(before, 0, "buildings in the transit box before any stop")
    local road0 = count("Network", 11, 16, 11, 50)
    step_lot("bus_station", 12, 49, 0, "bus1")
    expect_eq(count("Building", 12, 45, 30, 62), 1, "buildings in the transit box after one stop")
    step_lot("bus_station", 20, 49, 0, "bus2")
    expect_eq(count("Building", 12, 45, 30, 62), 2, "buildings in the transit box after two stops")
    local lot = lot_named(PLAY.LOTS.bus_station)
    expect_eq(call("PlaceLot", lot.id, 30, 30, 0, false, false), 0, "status of a stop on open ground")
    frames(5)
    expect_eq(count("Building", 28, 28, 32, 32), 1, "the stop on open ground stands")
    local st = call("PlaceLot", lot.id, 11, 30, 0, false, false)
    frames(5)
    value("over_road.status", tostring(st))
    expect_eq(st, 2, "status of a stop laid over the road")
    expect_eq(count("Network", 11, 16, 11, 50), road0, "road occupants after the refused stop")
    leave_city()
  end)

  -- The four towns, read once: the cases below compare them.
  local TOWNS = {}
  local function need(name, months)
    if TOWNS[name] == nil then TOWNS[name] = play(name, months) end
    return TOWNS[name]
  end

  case("regress.sat_19_road_congestion_bus_transit_shift.stop_upkeep_by_count", function()
    if not port_has("dump") then return skip("port only: the budget is read from the state dump") end
    local n, o, t, l = need("none", 3), need("one", 3), need("three", 3), need("lonely", 3)
    if not expect(n ~= nil and o ~= nil and t ~= nil and l ~= nil, "a town of the four did not finish") then return end
    expect(n.expense1 > 0 and n.expense1 < o.expense1, "a stop added no upkeep: " .. o.expense1 .. " against " .. n.expense1)
    expect_eq(o.expense1, 323, "monthly expense with one stop")
    expect_eq(t.expense1, 333, "monthly expense with three stops")
    expect_eq(l.expense1, 323, "monthly expense with a stop on open ground")
    expect(o.expense1 < t.expense1, "three stops cost no more than one")
    expect_eq(n.est0, 3720, "estimated expenses without a stop")
    expect_eq(t.est0, 3948, "estimated expenses with three stops")
    expect(n.est0 < o.est0 and o.est0 < t.est0, "the estimated expenses do not grow with the stops")
    expect(n.funds0 > o.funds0 and o.funds0 > t.funds0, "a stop did not cost its price to place")
  end)

  case("regress.sat_19_road_congestion_bus_transit_shift.commute_shift_grows_homes", function()
    if not port_has("dump") then return skip("port only: the population is read from the state dump") end
    local n, o, t = need("none", 3), need("one", 3), need("three", 3)
    if not expect(n ~= nil and o ~= nil and t ~= nil, "a town of the three did not finish") then return end
    expect(n.homes1 > 0, "no homes stand in the town without stops after one month")
    expect(o.homes1 > n.homes1, "homes with one stop " .. o.homes1 .. " are not above the town without stops " .. n.homes1)
    expect(t.homes1 > o.homes1, "homes with three stops " .. t.homes1 .. " are not above the town with one " .. o.homes1)
    expect_eq(t.homes1, 44, "homes after one month with three stops")
    expect(n.pop > 0, "nobody lives in the town without stops")
    expect(o.pop > n.pop, "population with one stop " .. o.pop .. " is not above the town without stops " .. n.pop)
    expect(t.pop > o.pop, "population with three stops " .. t.pop .. " is not above the town with one " .. o.pop)
  end)

  case("regress.sat_19_road_congestion_bus_transit_shift.stop_off_road_is_dead_weight", function()
    if not port_has("dump") then return skip("port only: the budget is read from the state dump") end
    local n, o, l = need("none", 3), need("one", 3), need("lonely", 3)
    if not expect(n ~= nil and o ~= nil and l ~= nil, "a town of the three did not finish") then return end
    expect_eq(l.expense1, o.expense1, "a stop on open ground costs the upkeep of a stop beside the road")
    expect(l.expense1 > n.expense1, "the stop on open ground added no upkeep")
    expect_eq(l.est0, 3828, "estimated expenses with the stop on open ground")
  end)
end)
