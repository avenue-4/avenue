-- scenarios/diff/net_roads_a.lua: the surface road networks one hypothesis at a time on a new
-- Timbuktu small city: what each drag answers, costs and leaves behind, then what the month does
-- with it. Each case writes status, funds taken and occupant count per drag.
--   kinds_cost: Street, Road, Avenue, One-way road and Dirt road, 10 tiles each on separate
--     rows (cost per kind), no time.
--   month_upkeep: the same Road and Avenue, then 1 month: the expense of maintenance.
--   crossing: a Road crossed by a Street and by an Avenue (rule cost of the junctions).
--   replace_same: the same Road dragged twice (the second answer and cost).
--   upgrade_road_avenue: Road, then an Avenue dragged over it (upgrade cost).
--   bulldoze_refund: a Road, then Demolish of half of it (status, funds delta, left occupants).
--   edge_refusal: drags that leave the map or have zero length.
--   dirt_to_road: Dirt road then a Road over it.
-- Run: tools/sc4diff.py scenarios/diff/net_roads_a.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate: every case is compared with the original's recording (evidence/original-snapshots/<case>.txt).
original_gate({ "net_roads_a.kinds_cost", "net_roads_a.month_upkeep", "net_roads_a.crossing", "net_roads_a.replace_same", "net_roads_a.upgrade_road_avenue", "net_roads_a.bulldoze_refund", "net_roads_a.edge_refusal", "net_roads_a.dirt_to_road" })

local NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12 }

-- One straight drag: status, funds taken and surface occupants in its box (no expect: a refusal
-- is a compared value).
local function place(kind, x1, z1, x2, z2, tag)
  guard()
  local before = play_funds()
  local st = call("PlaceNetwork", NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  local after = play_funds()
  value(tag .. ".status", tostring(st))
  if before ~= nil and after ~= nil then value(tag .. ".cost", before - after) end
  value(tag .. ".occupants", count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
  return st
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".pop", snapnum(s, "pop"))
  return s
end

local function month(tag)
  if advance_month() then look(tag) else note(tag .. " did not complete") end
end

local function demolish(x1, z1, x2, z2, tag)
  local before = play_funds()
  local st, cost = call("Demolish", x1, z1, x2, z2, "None")
  frames(2)
  local after = play_funds()
  value(tag .. ".status", tostring(st) .. " " .. tostring(cost))
  if before ~= nil and after ~= nil then value(tag .. ".funds_delta", after - before) end
  value(tag .. ".left", count({ "Network" }, x1, z1, x2, z2))
end

local function start()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  look("start")
  return true
end

main(function()
  case("net_roads_a.kinds_cost", function()
    if not start() then return end
    place("Street", 5, 10, 14, 10, "street")
    place("Road", 5, 14, 14, 14, "road")
    place("Avenue", 5, 18, 14, 18, "avenue")
    place("OneWayRoad", 5, 22, 14, 22, "oneway")
    place("DirtRoad", 5, 26, 14, 26, "dirt")
    look("built")
    leave_city()
  end)
  case("net_roads_a.month_upkeep", function()
    if not start() then return end
    place("Road", 5, 14, 14, 14, "road")
    place("Avenue", 5, 18, 14, 18, "avenue")
    look("built")
    month("m1")
    leave_city()
  end)
  case("net_roads_a.crossing", function()
    if not start() then return end
    place("Road", 5, 20, 30, 20, "road")
    place("Street", 15, 8, 15, 32, "street")
    place("Avenue", 25, 8, 25, 32, "avenue")
    look("built")
    leave_city()
  end)
  case("net_roads_a.replace_same", function()
    if not start() then return end
    place("Road", 5, 20, 20, 20, "first")
    place("Road", 5, 20, 20, 20, "second")
    look("built")
    leave_city()
  end)
  case("net_roads_a.upgrade_road_avenue", function()
    if not start() then return end
    place("Road", 5, 20, 20, 20, "road")
    place("Avenue", 5, 20, 20, 20, "avenue_over")
    look("built")
    leave_city()
  end)
  case("net_roads_a.bulldoze_refund", function()
    if not start() then return end
    place("Road", 5, 20, 20, 20, "road")
    look("built")
    demolish(5, 20, 12, 20, "half")
    look("after")
    leave_city()
  end)
  case("net_roads_a.edge_refusal", function()
    if not start() then return end
    place("Road", -3, 20, 10, 20, "left_edge")
    place("Road", 50, 20, 90, 20, "right_edge")
    place("Road", 20, 20, 20, 20, "single_tile")
    look("built")
    leave_city()
  end)
  case("net_roads_a.dirt_to_road", function()
    if not start() then return end
    place("DirtRoad", 5, 20, 20, 20, "dirt")
    place("Road", 5, 20, 20, 20, "road_over")
    look("built")
    month("m1")
    leave_city()
  end)
end)
