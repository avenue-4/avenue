-- scenarios/diff/sim_d17_power_cut.lua: buildings and a power cut.
-- A lot only develops where the lot developer finds power (it tests power on the lot before it
-- builds or keeps a building), and a building that loses power is flagged, loses its occupants
-- over the next months and may be abandoned. Cases compare the monthly lot-state counts, the
-- building counts and the powered/unpowered counts of the snapshot:
--   cut_early: the plant is demolished in month 2, while the first buildings are still small;
--   cut_late: the city grows for 6 months, then the plant goes, so established buildings decay;
--   cut_restore: the plant goes in month 4 and a new one is plopped in month 7, so the lots that
--     became unpowered are reached again and development resumes;
--   no_power_at_all: zones with roads and no plant, so nothing may develop (control).
-- Run: tools/sc4diff.py scenarios/diff/sim_d17_power_cut.lua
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
  "sim_d17_power_cut.cut_early",
  "sim_d17_power_cut.cut_late",
  "sim_d17_power_cut.cut_restore",
  "sim_d17_power_cut.no_power_at_all",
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
  case("sim_d17_power_cut.cut_early", function()
    if not city(false) then return end
    look("m0")
    if not run_months(1, 2) then return end
    step_demolish(9, 12, 12, 15, "demolish.plant")
    look("cut")
    run_months(3, 9)
    leave_city()
  end)
  case("sim_d17_power_cut.cut_late", function()
    if not city(false) then return end
    look("m0")
    if not run_months(1, 6) then return end
    step_demolish(9, 12, 12, 15, "demolish.plant")
    look("cut")
    run_months(7, 12)
    leave_city()
  end)
  case("sim_d17_power_cut.cut_restore", function()
    if not city(false) then return end
    look("m0")
    if not run_months(1, 4) then return end
    step_demolish(9, 12, 12, 15, "demolish.plant")
    look("cut")
    if not run_months(5, 6) then return end
    step_lot("coal", 9, 12, 0, "plant2")
    look("restored")
    run_months(7, 11)
    leave_city()
  end)
  case("sim_d17_power_cut.no_power_at_all", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_net("Road", 11, 16, 11, 50, "road")
    step_zone(1, 12, 16, 15, 44, "zone.R")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    look("m0")
    run_months(1, 6)
    leave_city()
  end)
end)
