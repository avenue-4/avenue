-- scenarios/diff/rosetta2_pollution_water_treatment.lua: industry polluting the air and the water of a piped town,
--   and the water treatment plant that cleans the water pollution, placed at different times.
--   no_treatment: two industrial zones (8 and 9) and a coal plant beside the piped homes, four months;
--   treatment_from_start: the same town with the water treatment plant joined to the pipe before the first month;
--   treatment_added_month2: the plant and its pipe added after month 2, two more months.
--   Each month records the snapshot (the pollution, water and land value grids by hash, water capacity and use,
--   watered and unwatered buildings, land value, money), the funds, the dump's pollution grid records, its
--   plumbing record and the water department's record and line items, and the buildings of each zone.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_pollution_water_treatment.lua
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

-- The dump's pollution grids, plumbing record and water department rows as values.
local function water_values(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return end
  local f = io.open(path, "r")
  if not f then return end
  local items = 0
  for line in f:lines() do
    local _, _, g = string.find(line, "^grid (pollution%d) ")
    if g then value(tag .. ".grid." .. g, line) end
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
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".buildings.I8", count("Building", 7, 16, 10, 40))
  value(tag .. ".buildings.I9", count("Building", 7, 41, 10, 50))
  value(tag .. ".buildings.treatment", count("Building", 13, 8, 18, 14))
  water_values(tag)
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    expect(snapnum(s, "water_used") >= 0, tag .. ": negative water consumption")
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

-- Coal plant on 9..12 x 12..15, road x = 11 southwards, homes x 12..15 over a pipe at x = 13 fed by a tower at
-- 13,15, industry west of the road (zone 8 on rows 16..40, zone 9 on rows 41..50).
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I8")
  step_zone(9, 7, 41, 10, 50, "zone.I9")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

-- The treatment plant north of the tower (13..18 x 8..14) and the pipe joining it to the network.
local function treatment(tag)
  local f0 = play_funds()
  step_lot("treatment", 13, 8, 0, tag)
  step_net("Pipe", 13, 14, 13, 15, tag .. ".pipe")
  local f1 = play_funds()
  if f0 ~= nil and f1 ~= nil then value(tag .. ".cost", f0 - f1) end
end

main(function()
  case("rosetta2_pollution_water_treatment.no_treatment", function()
    if not town() then return end
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_pollution_water_treatment.treatment_from_start", function()
    if not town() then return end
    treatment("treatment")
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_pollution_water_treatment.treatment_added_month2", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 2) then return end
    treatment("treatment")
    look("treated")
    if run_months(3, 4) then leave_city() end
  end)
end)
