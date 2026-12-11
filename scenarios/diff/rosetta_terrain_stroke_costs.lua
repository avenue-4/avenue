-- scenarios/diff/rosetta_terrain_stroke_costs.lua: the mayor's landscape tools stroke by stroke, as a player drags
--   them on a founded city: what each stroke moves and what it charges, when strokes repeat on the same ground,
--   meet a lowered neighbour or cross a road.
--   raise_stroke_ladder: three raise strokes over the same box; the centre's altitude and the cost after each;
--   lower_stroke_ladder: three lower strokes over another box (toward the water table), with the flora count;
--   level_across_raise_and_lower: one box raised, the box beside it lowered, then a level stroke over both;
--   raise_across_road: a road first, then a raise stroke across it; the road's occupants, cost and altitude.
--   The dump after each stroke carries the terrain altitude grid (compared by hash). Needs the UI input
--   (sc4test.click_item, altitude); a binary without it skips the case.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_terrain_stroke_costs.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

use("ui")
use("ui_routes")
use("terrain")

local function can_terraform()
  if not port_has("click_item") or not port_has("altitude") then
    skip("no UI input (sc4test.click_item/altitude)")
    return false
  end
  return true
end

local function fresh()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  port("deposit", 2000000)
  return true
end

-- The altitude of a cell, recorded; a number or nil.
local function alt(x, z, tag)
  local a = port("altitude", x, z)
  value(tag .. ".alt." .. x .. "." .. z, tostring(a))
  return type(a) == "number" and a or nil
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  return s
end

-- One stroke of `menu` (raise, lower, level) over a box: the centre's altitude before and after and the funds
-- taken are values. `dir` is +1 (must not go down), -1 (must not go up) or 0 (not checked).
local function stroke(menu, x1, z1, x2, z2, dir, tag)
  local cx, cz = math.floor((x1 + x2) / 2), math.floor((z1 + z2) / 2)
  local a0, f0 = alt(cx, cz, tag .. ".before"), play_funds()
  TERR.mayor_brush(menu, x1, z1, x2, z2, 12)
  local a1, f1 = alt(cx, cz, tag .. ".after"), play_funds()
  if f0 ~= nil and f1 ~= nil then value(tag .. ".cost", f0 - f1) end
  if a0 and a1 then
    if dir > 0 then expect(a1 >= a0, tag .. ": the raise lowered the ground " .. a0 .. " -> " .. a1) end
    if dir < 0 then expect(a1 <= a0, tag .. ": the lower raised the ground " .. a0 .. " -> " .. a1) end
  end
  return a0, a1
end

local function one_month()
  if advance_month() then look("m1") else fail_at(1, "the date did not move") end
end

main(function()
  case("rosetta_terrain_stroke_costs.raise_stroke_ladder", function()
    if not can_terraform() or not fresh() then return end
    look("m0")
    local k = 1
    while k <= 3 do
      stroke("raise", 30, 20, 34, 24, 1, "raise" .. k)
      look("raise" .. k)
      k = k + 1
    end
    one_month()
    leave_city()
  end)

  case("rosetta_terrain_stroke_costs.lower_stroke_ladder", function()
    if not can_terraform() or not fresh() then return end
    look("m0")
    local n0 = count("Flora", 40, 30, 46, 36)
    local k = 1
    while k <= 3 do
      stroke("lower", 40, 30, 46, 36, -1, "lower" .. k)
      look("lower" .. k)
      k = k + 1
    end
    value("flora", tostring(n0) .. " -> " .. tostring(count("Flora", 40, 30, 46, 36)))
    one_month()
    leave_city()
  end)

  case("rosetta_terrain_stroke_costs.level_across_raise_and_lower", function()
    if not can_terraform() or not fresh() then return end
    look("m0")
    stroke("raise", 20, 40, 24, 44, 1, "raise")
    stroke("lower", 26, 40, 30, 44, -1, "lower")
    look("rough")
    stroke("level", 19, 39, 31, 45, 0, "level")
    alt(22, 42, "levelled.raised")
    alt(28, 42, "levelled.lowered")
    look("levelled")
    one_month()
    leave_city()
  end)

  case("rosetta_terrain_stroke_costs.raise_across_road", function()
    if not can_terraform() or not fresh() then return end
    step_net("Road", 8, 40, 30, 40, "road")
    local n0 = count("Network", 16, 38, 22, 42)
    look("m0")
    stroke("raise", 16, 38, 22, 42, 0, "raise")
    value("road.occupants", tostring(n0) .. " -> " .. tostring(count("Network", 16, 38, 22, 42)))
    alt(8, 40, "road.west")
    alt(30, 40, "road.east")
    look("raised")
    one_month()
    leave_city()
  end)
end)
