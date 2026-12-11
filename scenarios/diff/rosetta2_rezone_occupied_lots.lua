-- scenarios/diff/rosetta2_rezone_occupied_lots.lua: residential that has grown for two months zoned over with another
--   family, with and without bulldozing it first, so what the zone tool answers on built lots (status, cost, the
--   buildings it removes or leaves) and what grows back are compared.
--   rezone_r_to_c: medium-density commercial (zone 5) dragged straight over the north part of the grown homes;
--   rezone_r_to_i: industry (zone 8) dragged over the same box;
--   demolish_then_rezone_c: the box bulldozed first (Demolish answers a cost and charges nothing), then zone 5.
--   Two months of growth, the change, then three more months (five in all). Every step records its answer, its
--   cost and the funds before and after (paused) and the buildings in the box; each month records the snapshot
--   (lots by zone and state, demand, money, population), the funds, the lots per family and the buildings of the
--   box and of the rest of the homes.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_rezone_occupied_lots.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The rezoned box (the north part of the homes) and the rest of the homes.
local BOX = { 12, 16, 15, 25 }
local REST = { 12, 26, 15, 36 }

-- PlaceZone whose answer is only recorded (a refusal is the original's answer, compared like any value).
local function try_zone(zone, x1, z1, x2, z2, tag)
  local f0 = play_funds()
  local st, cost = call("PlaceZone", zone, x1, z1, x2, z2)
  frames(2)
  local f1 = play_funds()
  value(tag, tostring(st) .. " " .. tostring(cost))
  if f0 ~= nil and f1 ~= nil then value(tag .. ".funds_delta", f0 - f1) end
  value(tag .. ".buildings", count("Building", x1, z1, x2, z2))
  return st == 0
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.box", count("Building", BOX[1], BOX[2], BOX[3], BOX[4]))
  value(tag .. ".buildings.rest", count("Building", REST[1], REST[2], REST[3], REST[4]))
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

-- Coal plant 9..12 x 12..15, road x = 11 southwards, low-density homes x 12..15 on rows 16..36, light industry
-- x 7..10 on rows 40..50 for jobs; two months of growth.
local function grown_town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 36, "zone.R")
  step_zone(8, 7, 40, 10, 50, "zone.I")
  look("m0")
  return run_months(1, 2)
end

main(function()
  case("rosetta2_rezone_occupied_lots.rezone_r_to_c", function()
    if not grown_town() then return end
    value("before.buildings", count("Building", BOX[1], BOX[2], BOX[3], BOX[4]))
    try_zone(5, BOX[1], BOX[2], BOX[3], BOX[4], "rezone.C")
    look("rezoned")
    if run_months(3, 5) then leave_city() end
  end)

  case("rosetta2_rezone_occupied_lots.rezone_r_to_i", function()
    if not grown_town() then return end
    value("before.buildings", count("Building", BOX[1], BOX[2], BOX[3], BOX[4]))
    try_zone(8, BOX[1], BOX[2], BOX[3], BOX[4], "rezone.I")
    look("rezoned")
    if run_months(3, 5) then leave_city() end
  end)

  case("rosetta2_rezone_occupied_lots.demolish_then_rezone_c", function()
    if not grown_town() then return end
    value("before.buildings", count("Building", BOX[1], BOX[2], BOX[3], BOX[4]))
    local f0 = play_funds()
    local st, cost = call("Demolish", BOX[1], BOX[2], BOX[3], BOX[4], "None")
    frames(2)
    local f1 = play_funds()
    value("demolish", tostring(st) .. " " .. tostring(cost))
    if f0 ~= nil and f1 ~= nil then value("demolish.funds_delta", f0 - f1) end
    value("demolish.buildings", count("Building", BOX[1], BOX[2], BOX[3], BOX[4]))
    try_zone(5, BOX[1], BOX[2], BOX[3], BOX[4], "rezone.C")
    look("rezoned")
    if run_months(3, 5) then leave_city() end
  end)
end)
