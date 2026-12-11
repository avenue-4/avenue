-- scenarios/diff/longrun_aging_stress.lua: 18-24 month runs for late-game mechanics that 2-6 month
-- cases miss. Four isolated single-hypothesis cases, each snapshotting every sixth month:
--   plant_aging_24m: a coal plant feeding a dense R/C/I town for 24 months (m00, m06, m12, m18, m24):
--     plant ageing, output, upkeep and demand drift over two full years;
--   multimodal_transit_18m: roads, an avenue, a bus station, a rail station and two subway stations
--     serving the same dense town for 18 months (m00, m06, m12, m18): commute and congestion;
--   garbage_saturation_18m: a small landfill zone plus a waste-to-energy plant for 18 months
--     (m00, m06, m12, m18): garbage, landfill fill, pollution and the plant's expenses;
--   boom_bust_cycle_18m: 6 months at a 5% tax (boom), 6 at 18% (bust), 6 at 7% (recovery).
-- Run: tools/sc4diff.py scenarios/diff/longrun_aging_stress.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "longrun_aging_stress.boom_bust_cycle_18m", "longrun_aging_stress.garbage_saturation_18m",
  "longrun_aging_stress.multimodal_transit_18m", "longrun_aging_stress.plant_aging_24m" })

-- Gate: all four cases are gated on the original (recorded 2x, 0 nondeterministic keys).

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".buildings.C", count("Building", 16, 16, 19, 44))
  value(tag .. ".buildings.I", count("Building", 7, 16, 10, 40))
  return s
end

-- Runs months first..last (one game month each); snapshots every sixth month ("m06", "m12"...).
local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    if math.mod(k, 6) == 0 then look(string.format("m%02d", k)) end
    k = k + 1
  end
  return true
end

-- The dense town: coal plant on 9..12 x 12..15, road x = 11 south from z 16, a second road x = 20,
-- residential x 12..15, commercial x 16..19, light industry x 7..10, and a water tower with pipe.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_net("Road", 20, 16, 20, 50, "road2")
  step_zone(3, 12, 16, 15, 44, "zone.R")
  step_zone(5, 16, 16, 19, 44, "zone.C")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("longrun_aging_stress.plant_aging_24m", function()
    if not town() then return end
    look("m00")
    if run_months(1, 24) then leave_city() end
  end)

  case("longrun_aging_stress.multimodal_transit_18m", function()
    if not town() then return end
    step_net("Road", 12, 48, 30, 48, "branch")
    step_net("Avenue", 12, 46, 30, 46, "avenue")
    step_lot("bus_station", 20, 49, 0, "bus", 2) -- the original refuses this site too (slope/terrain)
    step_net("Rail", 12, 56, 30, 56, "rail")
    step_lot("rail_station", 16, 53, 0, "rail_st")
    step_net("Subway", 12, 47, 28, 47, "subway")
    step_lot("subway_station", 12, 47, 0, "sub1")
    step_lot("subway_station", 28, 47, 0, "sub2")
    look("m00")
    if run_months(1, 18) then leave_city() end
  end)

  case("longrun_aging_stress.garbage_saturation_18m", function()
    if not town() then return end
    step_zone(14, 7, 41, 10, 46, "zone.landfill")
    step_lot("wte", 7, 47, 0, "wte")
    look("m00")
    if run_months(1, 18) then leave_city() end
  end)

  case("longrun_aging_stress.boom_bust_cycle_18m", function()
    if not town() then return end
    step_taxes({ all = 5 }, "tax.boom")
    look("m00")
    if not run_months(1, 6) then return end
    step_taxes({ all = 18 }, "tax.bust")
    if not run_months(7, 12) then return end
    step_taxes({ all = 7 }, "tax.recovery")
    if run_months(13, 18) then leave_city() end
  end)
end)
