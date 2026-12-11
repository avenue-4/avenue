-- scenarios/diff/sim_d12_budget.lua: transit budget lines over a year.
--   Every transit building adds to the monthly expense of its department; the original charges the
--   upkeep at the month end, scaled by the department's funding. The cases run 12 months with a
--   single transit kind each and then all of them together, so the funds and the department
--   ideal-funding and expense sums show how each kind's upkeep adds up (a bus stop, a rail station,
--   two subway stations, and the three together) against the baseline town of sim_d12_bus.none.
-- Run: tools/sc4diff.py scenarios/diff/sim_d12_budget.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt).
original_gate({
  "sim_d12_budget.bus_year",
  "sim_d12_budget.rail_year",
  "sim_d12_budget.subway_year",
  "sim_d12_budget.all_year",
})

-- The town every case starts from: coal plant on 9..12 x 12..15, a road running south from z = 16
-- at x = 11, a residential zone to the east, an industrial zone to the west, and a water tower
-- with its pipe. A branch road along z = 48 leads east for the transit sites.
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

-- The department table of the dump: total ideal funding and total expenses of every department,
-- so a transit building's budget line shows up in the sums.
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

local function sample(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  local i, e = dept_sums()
  value(tag .. ".dept.ideal", i)
  value(tag .. ".dept.expenses", e)
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".buildings.I", count("Building", 7, 16, 10, 40))
  value(tag .. ".buildings.transit", count("Building", 12, 45, 30, 62))
  return s
end

local function run_months(months)
  sample("m0")
  local k = 1
  while k <= months do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    sample("m" .. k)
    k = k + 1
  end
  return true
end

local function rail()
  step_net("Rail", 12, 56, 30, 56, "rail")
  step_lot("rail_station", 16, 53, 0, "rail_st")
end

local function subway()
  step_net("Subway", 12, 47, 28, 47, "subway")
  step_lot("subway_station", 12, 47, 0, "sub1")
  step_lot("subway_station", 28, 47, 0, "sub2")
end

main(function()
  case("sim_d12_budget.bus_year", function()
    if not town() then return end
    step_lot("bus_station", 12, 49, 0, "bus")
    if run_months(12) then leave_city() end
  end)
  case("sim_d12_budget.rail_year", function()
    if not town() then return end
    rail()
    if run_months(12) then leave_city() end
  end)
  case("sim_d12_budget.subway_year", function()
    if not town() then return end
    subway()
    if run_months(12) then leave_city() end
  end)
  case("sim_d12_budget.all_year", function()
    if not town() then return end
    step_lot("bus_station", 20, 49, 0, "bus")
    rail()
    subway()
    if run_months(12) then leave_city() end
  end)
end)
