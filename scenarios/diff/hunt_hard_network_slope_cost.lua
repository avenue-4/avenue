-- scenarios/diff/hunt_hard_network_slope_cost.lua: what a network costs when it is laid across
-- the sloped ground of a new Timbuktu small city, network kind by network kind.
-- The network tool charges, for one drag: the highest per-cell cost among the cell's network
-- kinds, plus a terrain term (the sum over the solved cells of |terrain altitude - corner height|
-- for the four corners, scaled by the tool's per-metre factor and rounded to an integer), plus
-- bridges, tunnels and intersection rules. On flat ground the terrain term is zero, so only long
-- drags across Timbuktu's hills show whether the port solves the same corner heights (the vertex
-- height constraint satisfier) and charges the same rounded amount. Each placement writes its
-- status, the funds taken (funds before minus funds after) and the occupant count of its box.
-- No helper with an expect is used, so a drag the original refuses is a compared value, not a
-- failure. Cases:
--   roads: Road, Street, One-way road and Dirt road drags crossing the whole map, then one month
--     (maintenance of what was built goes into the month's expense);
--   heavy: Rail, Avenue, Highway and Ground highway, whose slope limits are tighter, so the
--     satisfier reshapes more corners (and may refuse);
--   crossings: a Road grid of three by three lines, so the drags meet in intersections whose rule
--     cost is added once per crossing.
-- Run: tools/sc4diff.py scenarios/diff/hunt_hard_network_slope_cost.lua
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
  "hunt_hard_network_slope_cost.roads",
  "hunt_hard_network_slope_cost.heavy",
  "hunt_hard_network_slope_cost.crossings",
})

local NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12 }

-- One straight drag: status, funds taken and the surface occupants in its box.
local function place(kind, x1, z1, x2, z2, tag)
  local before = play_funds()
  local st = call("PlaceNetwork", NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  local after = play_funds()
  value(tag .. ".status", tostring(st))
  if before ~= nil and after ~= nil then
    value(tag .. ".cost", before - after)
  else
    value(tag .. ".cost", "no funds")
  end
  value(tag .. ".occupants", count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
end

local function look(tag)
  snapshot(tag)
  value(tag .. ".funds", play_funds())
end

main(function()
  case("hunt_hard_network_slope_cost.roads", function()
    if not play_new_city("Timbuktu", "small") then return end
    look("start")
    place("Road", 2, 30, 61, 30, "road")
    place("Street", 20, 2, 20, 61, "street")
    place("OneWayRoad", 2, 45, 61, 45, "oneway")
    place("DirtRoad", 45, 2, 45, 61, "dirt")
    look("built")
    PLAY.speed = "fast"
    if advance_month() then look("m1") end
    leave_city()
  end)
  case("hunt_hard_network_slope_cost.heavy", function()
    if not play_new_city("Timbuktu", "small") then return end
    look("start")
    place("Rail", 2, 20, 61, 20, "rail")
    place("Avenue", 30, 2, 30, 61, "avenue")
    place("Highway", 2, 50, 61, 50, "highway")
    place("GroundHighway", 55, 2, 55, 40, "ghighway")
    look("built")
    leave_city()
  end)
  case("hunt_hard_network_slope_cost.crossings", function()
    if not play_new_city("Timbuktu", "small") then return end
    look("start")
    local k = 1
    while k <= 3 do
      place("Road", 2, k * 16, 61, k * 16, "row" .. k)
      k = k + 1
    end
    k = 1
    while k <= 3 do
      place("Road", k * 16, 2, k * 16, 61, "col" .. k)
      k = k + 1
    end
    look("built")
    leave_city()
  end)
end)
