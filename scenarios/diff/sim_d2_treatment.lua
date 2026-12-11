-- scenarios/diff/sim_d2_treatment.lua: conditions at the water building.
--   plant: a water treatment plant added in month 4 beside a tower-fed city near industry; it cleans
--     water pollution and has its own monthly upkeep.
--   unpowered: a tower far from the power plant, with no power until a line reaches it in month 4.
--     A water building on a lot works at the lot's own efficiency, so power decides what it
--     produces. Each monthly pass also ages the producers and reads the pollution at their cell (a
--     source above the pollution limit produces nothing).
-- Run: tools/sc4diff.py scenarios/diff/sim_d2_treatment.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt); every recorded case is gated.
original_gate({ "sim_d2_treatment.plant", "sim_d2_treatment.unpowered" })

local WATER_DEPT = "aa4014b4"

-- The water records of one dump that the snapshot does not keep: the plumbing totals (with the
-- demand), the watered grid, and the water department's budget and line items.
local function water_values(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".water", "no dump")
    return
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".water", "dump unreadable")
    return
  end
  local items = 0
  for line in f:lines() do
    if string.find(line, "^sim plumbing ") then value(tag .. ".plumbing", line) end
    if string.find(line, "^grid water ") then value(tag .. ".grid", line) end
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
  water_values(tag)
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

-- Coal plant on 9..12 x 12..15, road x = 11 southwards, light industry x 7..10, residential
-- x 12..15. The cell (13, 15) touches the plant, so a water building there is powered.
local function base_city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  return true
end

main(function()
  case("sim_d2_treatment.plant", function()
    if not base_city() then return end
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    look("m0")
    if not run_months(1, 4) then return end
    step_lot("treatment", 13, 8, 0, "treatment")
    step_net("Pipe", 13, 14, 13, 15, "pipe.treatment")
    look("treated")
    run_months(5, 10)
    leave_city()
  end)
  case("sim_d2_treatment.unpowered", function()
    if not base_city() then return end
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_net("Pipe", 13, 44, 40, 44, "pipe.far")
    step_lot("tower", 40, 44, 0, "tower")
    look("m0")
    if not run_months(1, 3) then return end
    step_net("PowerLine", 16, 43, 40, 43, "line")
    look("lined")
    run_months(4, 7)
    leave_city()
  end)
end)
