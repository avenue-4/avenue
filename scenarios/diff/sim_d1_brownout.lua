-- scenarios/diff/sim_d1_brownout.lua: production against consumption.
-- The power simulator sums the output of every plant and the consumption of every powered
-- building; when consumption is above production the city is in shortage and buildings lose power
-- (the power-planning of the original shares what there is). Cases:
--   one_turbine: a single wind turbine (tiny output) feeds a large residential zone that grows
--     around it, so consumption overtakes production within a few months;
--   fixed_by_coal: the same start, then a coal plant is plopped in month 4 beside the turbine and
--     the shortage goes away on the next power pass;
--   plant_removed: a coal plant feeds the zones for four months and is then demolished, so
--     production falls to zero and every building turns unpowered.
-- Run: tools/sc4diff.py scenarios/diff/sim_d1_brownout.lua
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
original_gate({ "sim_d1_brownout.one_turbine", "sim_d1_brownout.fixed_by_coal", "sim_d1_brownout.plant_removed" })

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

local function turbine_city()
  if not city_with_zones() then return false end
  step_lot("wind", 14, 15, 0, "wind")
  zones(false)
  step_zone(8, 7, 16, 10, 40, "zone.I")
  return true
end

main(function()
  case("sim_d1_brownout.one_turbine", function()
    if not turbine_city() then return end
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
  case("sim_d1_brownout.fixed_by_coal", function()
    if not turbine_city() then return end
    look("m0")
    if not run_months(1, 3) then return end
    step_lot("coal", 9, 12, 0, "plant")
    look("plopped")
    run_months(4, 8)
    leave_city()
  end)
  case("sim_d1_brownout.plant_removed", function()
    if not city_with_zones() then return end
    step_lot("coal", 9, 12, 0, "plant")
    zones(true)
    look("m0")
    if not run_months(1, 4) then return end
    step_demolish(9, 12, 12, 15, "demolish.plant")
    look("removed")
    run_months(5, 8)
    leave_city()
  end)
end)
