-- scenarios/diff/sim_d1_lines.lua: power lines carry the plant's output over empty ground.
-- A building is powered only when it touches a producer or a conducting cell connected to one;
-- zones and buildings conduct among themselves but a road does not. The coal plant here sits on
-- 9..12 x 12..15 and the residential zone starts at z 24, leaving eight empty rows between them:
--   gap_line: a power line x = 12 from z 16 to z 23 bridges the gap, so the zone is powered;
--   no_line: the same city without the line; nothing reaches the zone, which stays dark and does
--     not develop (compare unpowered counts and growth);
--   late_line: no line for three months, then the line is laid; the powered counts jump after the
--     next monthly power pass (the grid is redone once a month).
-- Run: tools/sc4diff.py scenarios/diff/sim_d1_lines.lua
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
original_gate({ "sim_d1_lines.gap_line", "sim_d1_lines.no_line", "sim_d1_lines.late_line" })

local POWER_DEPT = tonumber("8910bc8a", 16)

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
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

-- Roads and zones shared by every case: road x = 11 from z 16 southwards, residential x 12..15
-- and light industry x 7..10 beside it, both touching the row z = 15 where a plant sits.
local function city_with_zones(with_industry)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  return true
end

local function zones(ind)
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  if ind then step_zone(8, 7, 16, 10, 40, "zone.I") end
end

local function gap_city()
  if not city_with_zones() then return false end
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 24, 15, 44, "zone.R")
  return true
end

main(function()
  case("sim_d1_lines.gap_line", function()
    if not gap_city() then return end
    step_net("PowerLine", 12, 16, 12, 23, "line")
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
  case("sim_d1_lines.no_line", function()
    if not gap_city() then return end
    look("m0")
    run_months(1, 6)
    leave_city()
  end)
  case("sim_d1_lines.late_line", function()
    if not gap_city() then return end
    look("m0")
    if not run_months(1, 3) then return end
    step_net("PowerLine", 12, 16, 12, 23, "line")
    look("laid")
    run_months(4, 8)
    leave_city()
  end)
end)
