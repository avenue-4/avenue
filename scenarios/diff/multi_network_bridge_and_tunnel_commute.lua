-- scenarios/diff/multi_network_bridge_and_tunnel_commute.lua: mixed networks over uneven ground feeding R/C/I zones.
--   road_avenue_rail_commute: a road spine, an avenue across the hills and a rail line, zones on both sides with
--     power and water; 6 months of growth with the network occupants, funds, population and lots per class each
--     month (commute and traffic are read from the dump's own fields);
--   subway_and_highway_links: a highway and a subway tunnel dragged across the whole tile (bridges and tunnels
--     where the ground asks for them), zones beside the road, then growth;
--   network_cut_and_repair: the road spine is bulldozed mid-way in month 3 and rebuilt in month 5; growth and
--     traffic must follow the cut and the repair.
-- Run: tools/sc4diff.py scenarios/diff/multi_network_bridge_and_tunnel_commute.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings", count("Building", 0, 0, 63, 63))
  value(tag .. ".network", count("Network", 0, 0, 63, 63))
  if s then
    value(tag .. ".lots.R", lots_of(s, "R"))
    value(tag .. ".lots.C", lots_of(s, "C"))
    value(tag .. ".lots.I", lots_of(s, "I"))
    expect(s.pop ~= nil and tonumber(s.pop) ~= nil and tonumber(s.pop) >= 0, tag .. ": the snapshot has no population row, or a negative one")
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

-- Drag that records a refusal as a value instead of failing: the terrain decides what a drag may do.
local function drag(kind, x1, z1, x2, z2, tag)
  guard()
  local f0 = play_funds()
  local st = call("PlaceNetwork", kind, x1, z1, x2, z2, false)
  frames(2)
  local f1 = play_funds()
  value(tag .. ".status", tostring(st))
  if f0 ~= nil and f1 ~= nil then value(tag .. ".cost", f0 - f1) end
  value(tag .. ".occupants", count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
  return st
end

local function base()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  port("deposit", 2000000)
  step_lot("coal", 9, 2, 0, "plant")
  return true
end

local function zones_and_utilities()
  step_zone(1, 12, 8, 15, 28, "zone.R")
  step_zone(4, 7, 8, 10, 18, "zone.C")
  step_zone(8, 7, 24, 10, 40, "zone.I")
  step_net("Pipe", 16, 8, 16, 28, "pipe")
  step_lot("tower", 17, 8, 0, "tower")
end

main(function()
  case("multi_network_bridge_and_tunnel_commute.road_avenue_rail_commute", function()
    if not base() then return end
    step_net("Road", 11, 6, 11, 50, "road")
    drag("Avenue", 2, 54, 61, 54, "ave")
    drag("Rail", 20, 6, 20, 56, "rail")
    zones_and_utilities()
    look("m0")
    run_months(1, 6)
    leave_city()
  end)

  case("multi_network_bridge_and_tunnel_commute.subway_and_highway_links", function()
    if not base() then return end
    step_net("Road", 11, 6, 11, 50, "road")
    drag("Highway", 2, 58, 61, 58, "hwy")
    drag("Subway", 4, 12, 4, 50, "sub")
    drag("Road", 2, 44, 61, 44, "cross")
    zones_and_utilities()
    look("m0")
    run_months(1, 5)
    leave_city()
  end)

  case("multi_network_bridge_and_tunnel_commute.network_cut_and_repair", function()
    if not base() then return end
    step_net("Road", 11, 6, 11, 50, "road")
    zones_and_utilities()
    if not run_months(1, 2) then return end
    local before = count("Network", 11, 6, 11, 50)
    local st = call("Demolish", 11, 20, 11, 30, "None")
    frames(3)
    value("cut.status", tostring(st))
    value("cut.network", tostring(before) .. " -> " .. tostring(count("Network", 11, 6, 11, 50)))
    expect_eq(st, 0, "Demolish of the road segment")
    if not run_months(3, 4) then return end
    step_net("Road", 11, 20, 11, 30, "repair")
    look("repaired")
    expect(count("Network", 11, 6, 11, 50) >= before, "the road was not repaired to its length")
    run_months(5, 7)
    leave_city()
  end)
end)
