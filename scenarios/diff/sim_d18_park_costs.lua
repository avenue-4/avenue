-- scenarios/diff/sim_d18_park_costs.lua: what parks cost and what they leave behind in the budget.
-- Placing a park charges its plop price at once and adds its monthly upkeep to the expense side, so the
-- funds, the monthly income/expense in the snapshot and the land value all depend on how many and which
-- parks stand. The cases compare a city with no parks against one with large recreation lots (soccer
-- field, tennis court) for 8 months.
--   none: control with no park.
--   sports: a soccer field and a tennis court by the zone.
-- Run: tools/sc4diff.py scenarios/diff/sim_d18_park_costs.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt); each one, and every case before it, matches it.
original_gate({ "sim_d18_park_costs.none", "sim_d18_park_costs.sports" })

local function lv_line(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".lv", "no dump")
    return
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".lv", "dump unreadable")
    return
  end
  for line in f:lines() do
    if string.find(line, "^sim landvalue ") then value(tag .. ".lv", line) end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  lv_line(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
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

-- Coal plant powers the residential zone x 12..15 z 16..44 through the road x = 11.
local function base_city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  return true
end

local function run_case(name, months, setup)
  case(name, function()
    if not base_city() then return end
    if setup then setup() end
    look("m0")
    run_months(1, months)
    leave_city()
  end)
end

main(function()
  run_case("sim_d18_park_costs.none", 8, nil)
  run_case("sim_d18_park_costs.sports", 8, function()
    step_lot("PZ3x5_ParkSoccerField", 16, 20, 0, "soccer")
    step_lot("PZ1x2_ParkTennisCourt1", 16, 34, 0, "tennis")
  end)
end)
