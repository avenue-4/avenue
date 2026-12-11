-- scenarios/diff/sim_d17_road_cut.lua: buildings and a road cut.
-- A zoned lot develops only while it touches a road that connects; the lot developer re-tests
-- the road access of existing buildings, and a building cut off from the road is vacated and
-- may be abandoned. Cases compare lot-state and building counts month by month:
--   road_demolished: the whole road is demolished after 5 months, so both zones lose access;
--   road_gap: a gap (z 24..26) is cut in the middle of the road, the far zones are cut off from
--     the plant side but still touch road pieces;
--   road_rebuilt: the road is demolished in month 4 and laid again in month 6;
-- Run: tools/sc4diff.py scenarios/diff/sim_d17_road_cut.lua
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
  "sim_d17_road_cut.road_demolished",
  "sim_d17_road_cut.road_gap",
  "sim_d17_road_cut.road_rebuilt",
})

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".lots.R", lots_of(s, "R"))
  value(tag .. ".lots.I", lots_of(s, "I"))
  value(tag .. ".bld.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".bld.I", count("Building", 7, 16, 10, 40))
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

-- Roads, zones and water shared by the cases: road x = 11 from z 16, residential x 12..15 and
-- light industry x 7..10 beside it, a coal plant on the row above, a pipe and tower on the east.
local function city(with_water)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  if with_water then
    step_net("Pipe", 16, 16, 16, 30, "pipe")
    step_lot("tower", 17, 16, 0, "tower")
  end
  return true
end

main(function()
  case("sim_d17_road_cut.road_demolished", function()
    if not city(false) then return end
    look("m0")
    if not run_months(1, 5) then return end
    step_demolish(11, 16, 11, 50, "demolish.road")
    look("cut")
    run_months(6, 11)
    leave_city()
  end)
  case("sim_d17_road_cut.road_gap", function()
    if not city(false) then return end
    look("m0")
    if not run_months(1, 5) then return end
    step_demolish(11, 24, 11, 26, "demolish.gap")
    look("cut")
    run_months(6, 10)
    leave_city()
  end)
  case("sim_d17_road_cut.road_rebuilt", function()
    if not city(false) then return end
    look("m0")
    if not run_months(1, 4) then return end
    step_demolish(11, 16, 11, 50, "demolish.road")
    look("cut")
    if not run_months(5, 5) then return end
    step_net("Road", 11, 16, 11, 50, "road2")
    look("rebuilt")
    run_months(6, 10)
    leave_city()
  end)
end)
