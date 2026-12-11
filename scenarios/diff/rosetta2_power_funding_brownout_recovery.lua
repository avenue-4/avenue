-- scenarios/diff/rosetta2_power_funding_brownout_recovery.lua: the power department's funding cut to 20 percent and
--   restored, on a plant with a wide margin and on one whose output barely covers the town, so the funding curve,
--   the brownout it causes and the recovery after the slider comes back are compared month by month.
--   coal_cut_20_restore: a coal plant (output far above the town's use); 100 percent for month 1, 20 percent for
--     months 2 and 3, 100 percent again for month 4;
--   wind_cut_20_restore: one wind turbine (output close to the town's use), the same schedule;
--   wind_step_ladder: one wind turbine, the slider at 100, 60, 20 and 100 percent, a month each.
--   Each look records the snapshot (production, consumption, plants, powered and unpowered buildings, lots powered,
--   the power grid by hash, money), the funds, the answer of every set_funding call and the power department's dump
--   record and line items.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_power_funding_brownout_recovery.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local POWER_DEPT = "8910bc8a"

-- The power department's record and line items of the dump as values.
local function power_values(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return end
  local f = io.open(path, "r")
  if not f then return end
  local items = 0
  for line in f:lines() do
    if string.find(line, "^dept " .. POWER_DEPT) then value(tag .. ".dept", line) end
    if string.find(line, "^line " .. POWER_DEPT) then
      items = items + 1
      value(tag .. ".line" .. items, line)
    end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".buildings.I", count("Building", 7, 16, 10, 40))
  power_values(tag)
  if s then
    value(tag .. ".margin", snapnum(s, "power_prod") - snapnum(s, "power_cons"))
    expect(snapnum(s, "power_prod") >= 0, tag .. ": negative power production")
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  return s
end

local function fund(fraction, tag)
  step_funding({ tonumber(POWER_DEPT, 16) }, fraction, tag)
  value(tag .. ".fraction", fraction)
end

-- Months first..last; before month k the slider moves to schedule[k] when that is set.
local function run_months(first, last, schedule)
  local k = first
  while k <= last do
    if schedule and schedule[k] then
      fund(schedule[k], "fund.m" .. k)
      look("set.m" .. k)
    end
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- Road x = 11 southwards, homes x 12..15 and light industry x 7..10 beside it, both touching row 15 where the
-- plant sits: a coal plant on 9..12 x 12..15, or one wind turbine on 14..15 x 15.
local function town(plant)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  if plant == "coal" then
    step_lot("coal", 9, 12, 0, "plant")
  else
    step_lot("wind", 14, 15, 0, "plant")
  end
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  return true
end

local CUT = { [2] = 0.2, [4] = 1.0 }
local LADDER = { [2] = 0.6, [3] = 0.2, [4] = 1.0 }

main(function()
  case("rosetta2_power_funding_brownout_recovery.coal_cut_20_restore", function()
    if not town("coal") then return end
    look("m0")
    if run_months(1, 4, CUT) then leave_city() end
  end)

  case("rosetta2_power_funding_brownout_recovery.wind_cut_20_restore", function()
    if not town("wind") then return end
    look("m0")
    if run_months(1, 4, CUT) then leave_city() end
  end)

  case("rosetta2_power_funding_brownout_recovery.wind_step_ladder", function()
    if not town("wind") then return end
    look("m0")
    if run_months(1, 4, LADDER) then leave_city() end
  end)
end)
