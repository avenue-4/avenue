-- scenarios/diff/rosetta_road_hierarchy_commute.lua: networks of mixed kinds joined at intersections, so every
--   commute crosses at least one junction between two network types and the trip lengths and congestion of the
--   traffic simulator depend on the hierarchy, not on one road type alone.
--   street_feeders_into_road: two streets tee into the main road; homes sit between the streets, shops at the head
--     of the road and industry across it;
--   avenue_trunk_with_road_ties: the trunk is an avenue and the two feeders are roads that tee into it;
--   oneway_couplet: two one-way roads in opposite directions on both sides of the homes, joined by a road at each
--     end (the drag direction sets the direction of travel);
--   dirt_road_spine: the dirt road as the only network of the town.
--   Each month records the snapshot (traffic grids, trip length, population, lots, demand), the funds and the
--   network and building occupants of the feeders' boxes. Placements whose site the original has not answered yet
--   record their status instead of failing.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_road_hierarchy_commute.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local NET_NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12, Monorail = 9 }

-- PlaceNetwork whose answer is only recorded (a refusal is the original's answer, compared like any value).
local function try_net(kind, x1, z1, x2, z2, tag)
  local st, cost = call("PlaceNetwork", NET_NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  value(tag, tostring(st) .. " " .. tostring(cost) .. " " .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2)
  value(tag .. ".occupants", count("Network", math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
  return st == 0
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".network", count("Network", 7, 16, 22, 50))
  value(tag .. ".buildings.north", count("Building", 12, 16, 22, 30))
  value(tag .. ".buildings.south", count("Building", 12, 31, 22, 44))
  value(tag .. ".buildings.I", count("Building", 7, 16, 10, 40))
  if s then expect(snapnum(s, "pop") >= 0, tag .. ": negative population") end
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

local function fresh()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 9, 12, 0, "plant")
  return true
end

-- Six months; the town must have at least one network occupant on its spine column at the end.
local function finish_case(x)
  look("m0")
  if not run_months(1, 6) then return end
  expect((count("Network", x, 16, x, 50) or 0) > 0, "no network occupant left on the spine at x = " .. x)
  leave_city()
end

main(function()
  case("rosetta_road_hierarchy_commute.street_feeders_into_road", function()
    if not fresh() then return end
    step_net("Road", 11, 16, 11, 50, "road")
    try_net("Street", 12, 24, 22, 24, "street.north")
    try_net("Street", 12, 34, 22, 34, "street.south")
    step_zone(4, 12, 16, 15, 23, "zone.C")
    step_zone(1, 12, 25, 22, 33, "zone.R.north")
    step_zone(1, 12, 35, 22, 44, "zone.R.south")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    finish_case(11)
  end)

  case("rosetta_road_hierarchy_commute.avenue_trunk_with_road_ties", function()
    if not fresh() then return end
    step_net("Avenue", 11, 16, 11, 50, "avenue")
    try_net("Road", 12, 24, 22, 24, "road.north")
    try_net("Road", 12, 34, 22, 34, "road.south")
    step_zone(4, 13, 16, 16, 23, "zone.C")
    step_zone(1, 13, 25, 22, 33, "zone.R.north")
    step_zone(1, 13, 35, 22, 44, "zone.R.south")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    step_net("Pipe", 14, 15, 14, 44, "pipe")
    step_lot("tower", 14, 15, 0, "tower")
    finish_case(11)
  end)

  case("rosetta_road_hierarchy_commute.oneway_couplet", function()
    if not fresh() then return end
    step_net("OneWayRoad", 11, 16, 11, 50, "oneway.south")
    try_net("OneWayRoad", 16, 50, 16, 16, "oneway.north")
    try_net("Road", 12, 16, 15, 16, "link.north")
    try_net("Road", 12, 45, 15, 45, "link.south")
    step_zone(1, 12, 17, 15, 44, "zone.R")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    finish_case(11)
  end)

  case("rosetta_road_hierarchy_commute.dirt_road_spine", function()
    if not fresh() then return end
    local ok = try_net("DirtRoad", 11, 16, 11, 50, "dirt")
    step_zone(1, 12, 16, 15, 44, "zone.R")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    if ok then
      finish_case(11)
    else
      look("m0")
      run_months(1, 6)
      leave_city()
    end
  end)
end)
