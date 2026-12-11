-- scenarios/diff/rosetta2_zone_footprint_shapes.lua: square zone drags of 1x1, 2x2, 3x3 and 4x4 cells beside one
--   road, for each zone family, so the zone tool's cost per drag, the way it cuts each square into lots and the
--   growth each square gets are compared shape by shape.
--   residential_shapes: low-density residential (zone 1), four months;
--   commercial_shapes: low-density commercial (zone 4), four months;
--   industrial_shapes: industry (zone 8), four months.
--   The four squares sit east of the road, touching one another down the column (1x1 on row 16, 2x2 on 17..18,
--   3x3 on 19..21, 4x4 on 22..25), so power reaches each from the plant above through the one before it. Every
--   drag records its PlaceZone answer and cost and the funds before and after (paused); each month records the
--   snapshot (lots by zone and state, demand, money, population), the funds and the buildings of each square.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_zone_footprint_shapes.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The squares: { size, top row }; each one's left column is x = 12, beside the road at x = 11.
local SQUARES = { { 1, 16 }, { 2, 17 }, { 3, 19 }, { 4, 22 } }

-- PlaceZone whose answer is only recorded (a refusal is the original's answer, compared like any value).
local function try_zone(zone, x1, z1, x2, z2, tag)
  local f0 = play_funds()
  local st, cost = call("PlaceZone", zone, x1, z1, x2, z2)
  frames(2)
  local f1 = play_funds()
  value(tag, tostring(st) .. " " .. tostring(cost) .. " " .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2)
  if f0 ~= nil and f1 ~= nil then value(tag .. ".funds_delta", f0 - f1) end
  return st == 0
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  local i = 1
  while SQUARES[i] do
    local n, z = SQUARES[i][1], SQUARES[i][2]
    value(tag .. ".buildings." .. n .. "x" .. n, count("Building", 12, z, 12 + n - 1, z + n - 1))
    i = i + 1
  end
  if s then
    value(tag .. ".lots.RCI", lots_of(s, "R") .. " " .. lots_of(s, "C") .. " " .. lots_of(s, "I"))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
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

-- Coal plant 9..12 x 12..15 (its corner 12,15 touches the 1x1 square), road x = 11 from row 16 southwards, then
-- the four squares of `zone`. The case expects at least one square zoned.
local function town(zone)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  local zoned = 0
  local i = 1
  while SQUARES[i] do
    local n, z = SQUARES[i][1], SQUARES[i][2]
    guard()
    if try_zone(zone, 12, z, 12 + n - 1, z + n - 1, "zone" .. zone .. "." .. n .. "x" .. n) then zoned = zoned + 1 end
    i = i + 1
  end
  value("zoned", zoned)
  expect(zoned > 0, "no square of zone " .. zone .. " was zoned")
  return true
end

main(function()
  case("rosetta2_zone_footprint_shapes.residential_shapes", function()
    if not town(1) then return end
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_zone_footprint_shapes.commercial_shapes", function()
    if not town(4) then return end
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_zone_footprint_shapes.industrial_shapes", function()
    if not town(8) then return end
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)
end)
