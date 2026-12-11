-- scenarios/diff/sim_d17_water_cut.lua: buildings and a water cut.
-- The lot developer tests water on a lot as well as power: with power but no water the lots
-- develop less and built lots are marked unwatered; a pipe that is cut off from the tower
-- has the same effect on everything behind it. Cases compare lot-state counts, building counts
-- and watered/unwatered counts month by month:
--   tower_removed: tower demolished after 5 months of growth;
--   pipe_cut: the pipe is demolished in the middle (z 22..23) so the zones behind the cut lose water
--     but the tower and the near half keep it;
--   tower_restored: tower demolished in month 4, plopped again in month 7;
--   never_watered: a city with power and road but no water at all (control for the water gate).
-- Run: tools/sc4diff.py scenarios/diff/sim_d17_water_cut.lua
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
  "sim_d17_water_cut.tower_removed",
  "sim_d17_water_cut.pipe_cut",
  "sim_d17_water_cut.tower_restored",
  "sim_d17_water_cut.never_watered",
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
  case("sim_d17_water_cut.tower_removed", function()
    if not city(true) then return end
    look("m0")
    if not run_months(1, 5) then return end
    step_demolish(17, 16, 17, 16, "demolish.tower")
    look("cut")
    run_months(6, 11)
    leave_city()
  end)
  case("sim_d17_water_cut.pipe_cut", function()
    if not city(true) then return end
    look("m0")
    if not run_months(1, 4) then return end
    step_demolish(16, 22, 16, 23, "demolish.pipe")
    look("cut")
    run_months(5, 10)
    leave_city()
  end)
  case("sim_d17_water_cut.tower_restored", function()
    if not city(true) then return end
    look("m0")
    if not run_months(1, 4) then return end
    step_demolish(17, 16, 17, 16, "demolish.tower")
    look("cut")
    if not run_months(5, 6) then return end
    step_lot("tower", 17, 16, 0, "tower2")
    look("restored")
    run_months(7, 11)
    leave_city()
  end)
  case("sim_d17_water_cut.never_watered", function()
    if not city(false) then return end
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
end)
