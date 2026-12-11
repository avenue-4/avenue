-- scenarios/diff/rosetta_garbage_capacity.lua: where a town's garbage goes when its landfill is too small, out of
--   reach of the roads, joined late by a recycling center, or one of two landfills is taken away. The garbage
--   collected each month has to fit somewhere a truck can reach; what does not fit stays in the town as
--   pollution and lowers desirability.
--   tiny_landfill: a 2x2 landfill zone beside the road for a town of homes and industry;
--   landfill_without_road: a landfill zone far from every road (garbage cannot be hauled to it);
--   landfill_then_recycling: a large landfill for four months, then a recycling center beside the industry;
--   two_landfills_one_removed: a landfill at each end of the industry; the north one is bulldozed in month 4.
--   Each month records the snapshot (the pollution and land value grids, lots per class and state including the
--   landfill lots, money), the funds and the sums of the departments' ideal funding and expenses.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_garbage_capacity.lua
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
  value(tag .. ".buildings.west", count("Building", 2, 16, 10, 46))
  if s then
    -- Class "X": lots outside R/C/I (the landfill zone and the plopped lots).
    value(tag .. ".lots.X", lots_of(s, "X"))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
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

-- Coal plant, road x = 11 from z = 16, homes east of it, a pipe and a tower; the industry and landfills are the
-- case's (west of the road).
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("rosetta_garbage_capacity.tiny_landfill", function()
    if not town() then return end
    step_zone(8, 7, 16, 10, 38, "zone.I")
    step_zone(14, 9, 41, 10, 42, "zone.landfill")
    look("m0")
    run_months(1, 8)
    leave_city()
  end)

  case("rosetta_garbage_capacity.landfill_without_road", function()
    if not town() then return end
    step_zone(8, 7, 16, 10, 38, "zone.I")
    -- No road reaches this box: the zone tool's answer is recorded, whatever it is.
    local st, cost = call("PlaceZone", 14, 2, 20, 5, 25)
    value("zone.landfill", tostring(st) .. " " .. tostring(cost))
    look("m0")
    run_months(1, 8)
    leave_city()
  end)

  case("rosetta_garbage_capacity.landfill_then_recycling", function()
    if not town() then return end
    step_zone(8, 7, 16, 10, 32, "zone.I")
    step_zone(14, 7, 41, 10, 46, "zone.landfill")
    look("m0")
    if not run_months(1, 4) then return end
    local _, e0 = dept_sums()
    step_lot("recycling", 7, 34, 0, "recycling")
    look("recycling")
    local _, e1 = dept_sums()
    expect(e1 >= e0, "the department expenses fell when the recycling center was placed")
    run_months(5, 8)
    leave_city()
  end)

  case("rosetta_garbage_capacity.two_landfills_one_removed", function()
    if not town() then return end
    step_zone(14, 7, 16, 10, 22, "zone.landfill.north")
    step_zone(8, 7, 24, 10, 38, "zone.I")
    step_zone(14, 7, 41, 10, 46, "zone.landfill.south")
    look("m0")
    if not run_months(1, 4) then return end
    expect(step_demolish(7, 16, 10, 22, "demolish.landfill.north"), "Demolish of the north landfill")
    look("removed")
    run_months(5, 8)
    leave_city()
  end)
end)
