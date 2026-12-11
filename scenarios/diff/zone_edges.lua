-- scenarios/diff/zone_edges.lua: zone edge cases around a growing residential zone.
--   power_cut / water_cut: the plant or the water tower is demolished after growth;
--   tax20: every tax goes to 20 percent after growth; dezone_developed: part of the developed
--   zone is dezoned; rezone_low_high: low density is zoned over as high density; zone_over_road:
--   a zone is dragged across the road; map_edge: a zone on the west border of the map;
--   no_road: a zone not touching any street. Each compares lot states, buildings and funds.
-- Run: tools/sc4diff.py scenarios/diff/zone_edges.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate: every case compares its values with the original\'s recording.
original_gate({ "zone_edges.power_cut", "zone_edges.water_cut", "zone_edges.tax20", "zone_edges.dezone_developed", "zone_edges.rezone_low_high", "zone_edges.zone_over_road", "zone_edges.map_edge", "zone_edges.no_road" })

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".lots.R", lots_of(s, "R"))
  value(tag .. ".bld.R", count("Building", 12, 16, 15, 44))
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

-- Coal plant, road x = 11, residential x 12..15, pipe x = 13 and tower.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

-- A raw PlaceZone whose status is only recorded (the original may refuse it).
local function raw_zone(zone, x1, z1, x2, z2, tag)
  local st, cost = call("PlaceZone", zone, x1, z1, x2, z2)
  value(tag, tostring(st) .. " " .. tostring(cost))
  frames(2)
  return st
end

main(function()
  case("zone_edges.power_cut", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 3) then return end
    step_demolish(9, 12, 12, 15, "demolish.plant")
    look("cut")
    run_months(4, 6)
    leave_city()
  end)
  case("zone_edges.water_cut", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 3) then return end
    step_demolish(13, 15, 13, 15, "demolish.tower")
    look("cut")
    run_months(4, 6)
    leave_city()
  end)
  case("zone_edges.tax20", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 3) then return end
    step_taxes({ all = 20 }, "tax20")
    run_months(4, 7)
    leave_city()
  end)
  case("zone_edges.dezone_developed", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 3) then return end
    step_zone(0, 12, 16, 15, 30, "dezone")
    look("dezoned")
    run_months(4, 6)
    leave_city()
  end)
  case("zone_edges.rezone_low_high", function()
    if not town() then return end
    look("m0")
    if not run_months(1, 3) then return end
    raw_zone(3, 12, 16, 15, 44, "rezone")
    look("rezoned")
    run_months(4, 6)
    leave_city()
  end)
  case("zone_edges.zone_over_road", function()
    if not town() then return end
    raw_zone(1, 9, 20, 13, 24, "over_road")
    look("m0")
    run_months(1, 3)
    leave_city()
  end)
  case("zone_edges.map_edge", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_lot("coal", 9, 12, 0, "plant")
    step_net("Road", 4, 16, 10, 16, "road.link")
    step_net("Road", 4, 16, 4, 50, "road.edge")
    raw_zone(1, 0, 17, 3, 44, "zone.edge")
    step_net("Pipe", 2, 15, 2, 44, "pipe")
    step_lot("tower", 2, 15, 0, "tower")
    look("m0")
    run_months(1, 4)
    leave_city()
  end)
  case("zone_edges.no_road", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_lot("coal", 9, 12, 0, "plant")
    raw_zone(1, 20, 16, 23, 44, "zone.isolated")
    look("m0")
    run_months(1, 3)
    leave_city()
  end)
end)
