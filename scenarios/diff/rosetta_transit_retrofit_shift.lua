-- scenarios/diff/rosetta_transit_retrofit_shift.lua: transit added to (or taken from) a town whose commuters
--   already travel by car, so the traffic simulator has to move existing trips to the new mode mid-run instead of
--   routing a fresh town over it from the first day.
--   bus_retrofit_month3: three car-only months, then two bus stations (one by the homes, one by the industry);
--   bus_removed_month4: the same two stations from the first day, both bulldozed after month 4;
--   rail_retrofit_with_feeders: three car-only months, then a rail line, a passenger station and the two roads
--     that reach it from the main road;
--   subway_pair_retrofit: three car-only months, then a subway line with a station at each end beside the branch
--     road.
--   Each month records the snapshot (traffic grids, trip length, population, demand, money), the funds, the sums
--   of the departments' ideal funding and expenses (the transit lines of the budget) and the transit buildings.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_transit_retrofit_shift.lua
-- sc4test: timeout 1200
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Total ideal funding and expenses of every department in the dump.
local function dept_sums()
  local ideal, exp = 0, 0
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return ideal, exp end
  local f = io.open(path, "r")
  if not f then return ideal, exp end
  for line in f:lines() do
    local _, _, k, i, e = string.find(line, "^dept (%x+) .- ideal=(%S+) expenses=(%S+)")
    if k then
      ideal = ideal + (tonumber(i) or 0)
      exp = exp + (tonumber(e) or 0)
    end
  end
  f:close()
  return ideal, exp
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  local i, e = dept_sums()
  value(tag .. ".dept.ideal", i)
  value(tag .. ".dept.expenses", e)
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".buildings.I", count("Building", 7, 16, 10, 40))
  value(tag .. ".buildings.transit", count("Building", 10, 45, 30, 62))
  if s then expect(snapnum(s, "pop") >= 0, tag .. ": negative population") end
  return s
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- Coal plant on 9..12 x 12..15, road x = 11 from z = 16, a branch road along z = 48, homes east of the road,
-- light industry west of it, pipe and tower.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_net("Road", 12, 48, 30, 48, "branch")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

local function buses()
  step_lot("bus_station", 12, 49, 0, "bus.homes")
  step_lot("bus_station", 10, 45, 0, "bus.industry")
end

main(function()
  case("rosetta_transit_retrofit_shift.bus_retrofit_month3", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 3) then return end
    local _, e0 = dept_sums()
    buses()
    look("retrofit")
    local _, e1 = dept_sums()
    expect(e1 >= e0, "the department expenses fell when two bus stations were added")
    run_months(4, 8)
    leave_city()
  end)

  case("rosetta_transit_retrofit_shift.bus_removed_month4", function()
    if not town() then return end
    buses()
    look("m0")
    if not run_months(1, 4) then return end
    expect(step_demolish(12, 49, 12, 49, "demolish.bus.homes"), "Demolish of the homes' bus station")
    expect(step_demolish(10, 45, 10, 45, "demolish.bus.industry"), "Demolish of the industry's bus station")
    look("removed")
    run_months(5, 8)
    leave_city()
  end)

  case("rosetta_transit_retrofit_shift.rail_retrofit_with_feeders", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 3) then return end
    step_net("Rail", 12, 56, 30, 56, "rail")
    step_net("Road", 11, 51, 11, 56, "link.south")
    step_net("Road", 12, 52, 20, 52, "link.east")
    step_lot("rail_station", 16, 53, 0, "station")
    look("retrofit")
    run_months(4, 8)
    leave_city()
  end)

  case("rosetta_transit_retrofit_shift.subway_pair_retrofit", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 3) then return end
    step_net("Subway", 12, 47, 28, 47, "subway")
    step_lot("subway_station", 12, 47, 0, "sub.west")
    step_lot("subway_station", 28, 47, 0, "sub.east")
    look("retrofit")
    run_months(4, 8)
    leave_city()
  end)
end)
