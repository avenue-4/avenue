-- scenarios/diff/rosetta2_water_funding_pressure_drop.lua: the water department's funding at 40 percent against
--   full funding, on a tower-fed town of medium-density homes, so the capacity the slider leaves, the buildings that
--   lose water and the money saved are compared month by month.
--   full_funding_control: 100 percent for four months;
--   cut_to_40_after_month1: 100 percent for month 1, 40 percent for months 2..4;
--   cut_to_40_then_restore: 40 percent from the founding for months 1 and 2, 100 percent for months 3 and 4.
--   Each look records the snapshot (capacity, consumption, pipes, watered and unwatered buildings, lots by state,
--   the water grid by hash, money), the funds, the answer of every set_funding call, the dump's plumbing record and
--   the water department's record and line items, and the buildings of the north and south halves of the homes.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_water_funding_pressure_drop.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local WATER_DEPT = "aa4014b4"

-- The dump's plumbing record and the water department's rows as values.
local function water_values(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return end
  local f = io.open(path, "r")
  if not f then return end
  local items = 0
  for line in f:lines() do
    if string.find(line, "^sim plumbing ") then value(tag .. ".plumbing", line) end
    if string.find(line, "^dept " .. WATER_DEPT) then value(tag .. ".dept", line) end
    if string.find(line, "^line " .. WATER_DEPT) then
      items = items + 1
      value(tag .. ".line" .. items, line)
    end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.north", count("Building", 12, 16, 15, 29))
  value(tag .. ".buildings.south", count("Building", 12, 30, 15, 44))
  water_values(tag)
  if s then
    value(tag .. ".spare", snapnum(s, "water_cap") - snapnum(s, "water_used"))
    expect(snapnum(s, "water_used") >= 0, tag .. ": negative water consumption")
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  return s
end

local function fund(fraction, tag)
  step_funding({ tonumber(WATER_DEPT, 16) }, fraction, tag)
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

-- Coal plant 9..12 x 12..15, road x = 11 southwards, medium-density homes x 12..15 over a pipe at x = 13 fed by a
-- tower at 13,15, light industry x 7..10.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(2, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("rosetta2_water_funding_pressure_drop.full_funding_control", function()
    if not town() then return end
    look("m0")
    if run_months(1, 4, { [1] = 1.0 }) then leave_city() end
  end)

  case("rosetta2_water_funding_pressure_drop.cut_to_40_after_month1", function()
    if not town() then return end
    look("m0")
    if run_months(1, 4, { [2] = 0.4 }) then leave_city() end
  end)

  case("rosetta2_water_funding_pressure_drop.cut_to_40_then_restore", function()
    if not town() then return end
    look("m0")
    if run_months(1, 4, { [1] = 0.4, [3] = 1.0 }) then leave_city() end
  end)
end)
