-- scenarios/diff/net_highway_a.lua: the highway networks one hypothesis at a time on a new
-- Timbuktu small city (a ground highway is the at-grade kind). Each
-- case writes status, funds taken and occupant count per drag; the funds figures include the
-- terrain, bridge and junction terms.
--   highway_cost: a Highway across the map and a short one, no time.
--   ground_cost: a GroundHighway drag and its cost against the Highway.
--   month_upkeep: a Highway, 1 month: maintenance in the expense.
--   cross_road: a Highway dragged across an existing Road (junction rule or refusal).
--   ramp_on_road: a Highway whose end touches the end of a Road (on-ramp wiring).
--   highway_over_highway: two Highways crossing each other (interchange answer).
--   bulldoze_refund: a Highway, then Demolish of its middle part.
--   diagonal_slope: long Highway and GroundHighway north-south drags, the slope term of the cost.
-- Run: tools/sc4diff.py scenarios/diff/net_highway_a.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate: every case is compared with the original's recording (evidence/original-snapshots/<case>.txt).
original_gate({ "net_highway_a.highway_cost", "net_highway_a.ground_cost", "net_highway_a.month_upkeep", "net_highway_a.cross_road", "net_highway_a.ramp_on_road", "net_highway_a.highway_over_highway", "net_highway_a.bulldoze_refund", "net_highway_a.diagonal_slope" })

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
  case("net_highway_a.highway_cost", function()
    if not start() then return end
    place("Highway", 4, 10, 58, 10, "long")
    place("Highway", 4, 40, 14, 40, "short")
    look("built")
    leave_city()
  end)
  case("net_highway_a.ground_cost", function()
    if not start() then return end
    place("GroundHighway", 4, 10, 58, 10, "long")
    place("GroundHighway", 4, 40, 14, 40, "short")
    look("built")
    leave_city()
  end)
  case("net_highway_a.month_upkeep", function()
    if not start() then return end
    place("Highway", 4, 20, 40, 20, "highway")
    look("built")
    month("m1")
    leave_city()
  end)
  case("net_highway_a.cross_road", function()
    if not start() then return end
    place("Road", 30, 4, 30, 58, "road")
    place("Highway", 4, 30, 58, 30, "highway")
    look("built")
    leave_city()
  end)
  case("net_highway_a.ramp_on_road", function()
    if not start() then return end
    place("Road", 20, 20, 20, 40, "road")
    place("Highway", 20, 41, 50, 41, "highway_end")
    look("built")
    month("m1")
    leave_city()
  end)
  case("net_highway_a.highway_over_highway", function()
    if not start() then return end
    place("Highway", 4, 30, 58, 30, "east_west")
    place("Highway", 30, 4, 30, 58, "north_south")
    look("built")
    leave_city()
  end)
  case("net_highway_a.bulldoze_refund", function()
    if not start() then return end
    place("Highway", 4, 20, 40, 20, "highway")
    look("built")
    demolish(15, 20, 25, 20, "middle")
    look("after")
    leave_city()
  end)
  case("net_highway_a.diagonal_slope", function()
    if not start() then return end
    place("Highway", 50, 4, 50, 58, "north_south")
    place("GroundHighway", 40, 4, 40, 58, "ground_ns")
    look("built")
    leave_city()
  end)
end)
