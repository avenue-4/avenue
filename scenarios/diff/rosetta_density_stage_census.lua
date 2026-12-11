-- scenarios/diff/rosetta_density_stage_census.lua: dense zones and their growth stages, month by month, under
--   changes of zoning, water and frontage. A lot's state and the number of its kind of lots in each state are the
--   census the growth simulator leaves; denser zones need water and a network that carries their traffic to grow
--   past the first stages.
--   upzone_grown_low_block: low-density homes grown for four months, then the same box zoned high density over
--     the grown lots (the zone tool's answer recorded), six more months;
--   high_density_water_late: high-density homes and industry dry for four months, then a pipe and a tower;
--   commercial_high_on_avenue: high-density shops and homes along an avenue, with water from the first day;
--   street_frontage_high_density: high-density homes whose only frontage is a street.
--   Each month records the snapshot (lots per class and state, population grids, demand, water, money), the funds
--   and the buildings of each zone box.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_density_stage_census.lua
-- sc4test: timeout 1200
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The zone boxes of the current case: { { name, x1, z1, x2, z2 }, ... }.
local BOXES = {}

-- Lots of a class by state, from a snapshot: "s1:n s2:n ..." in state order.
local function census(s, class)
  local states = {}
  for k, v in pairs(s) do
    local _, _, c, st = string.find(k, "^lots_(%a)_s(.+)$")
    if c == class then table.insert(states, st .. ":" .. v) end
  end
  table.sort(states)
  return table.concat(states, " ")
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  local i = 1
  while BOXES[i] do
    local b = BOXES[i]
    value(tag .. ".buildings." .. b[1], count("Building", b[2], b[3], b[4], b[5]))
    i = i + 1
  end
  if s then
    value(tag .. ".census.R", census(s, "R"))
    value(tag .. ".census.C", census(s, "C"))
    value(tag .. ".census.I", census(s, "I"))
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

local function fresh(boxes)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  BOXES = boxes
  step_lot("coal", 9, 12, 0, "plant")
  return true
end

main(function()
  case("rosetta_density_stage_census.upzone_grown_low_block", function()
    if not fresh({ { "R", 12, 16, 15, 44 }, { "I", 7, 16, 10, 40 } }) then return end
    step_net("Road", 11, 16, 11, 50, "road")
    step_zone(1, 12, 16, 15, 44, "zone.R.low")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    look("m0")
    if not run_months(1, 4) then return end
    local b0 = count("Building", 12, 16, 15, 44)
    local st, cost = call("PlaceZone", 3, 12, 16, 15, 44)
    frames(2)
    value("upzone", tostring(st) .. " " .. tostring(cost))
    value("upzone.buildings", tostring(b0) .. " -> " .. tostring(count("Building", 12, 16, 15, 44)))
    look("upzoned")
    if not run_months(5, 10) then return end
    expect(lots_of(PLAY.last, "R") > 0, "no residential lot left after the upzoning")
    leave_city()
  end)

  case("rosetta_density_stage_census.high_density_water_late", function()
    if not fresh({ { "R", 12, 16, 15, 44 }, { "I", 7, 16, 10, 40 } }) then return end
    step_net("Road", 11, 16, 11, 50, "road")
    step_zone(3, 12, 16, 15, 44, "zone.R")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    look("m0")
    if not run_months(1, 4) then return end
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    look("watered")
    if not run_months(5, 9) then return end
    expect(snapnum(PLAY.last, "water_cap") > 0, "no water capacity five months after the tower")
    leave_city()
  end)

  case("rosetta_density_stage_census.commercial_high_on_avenue", function()
    if not fresh({ { "C", 13, 16, 16, 30 }, { "R", 13, 31, 16, 44 }, { "I", 7, 16, 10, 40 } }) then return end
    step_net("Avenue", 11, 16, 11, 50, "avenue")
    step_zone(6, 13, 16, 16, 30, "zone.C")
    step_zone(3, 13, 31, 16, 44, "zone.R")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    step_net("Pipe", 14, 15, 14, 44, "pipe")
    step_lot("tower", 14, 15, 0, "tower")
    look("m0")
    if not run_months(1, 9) then return end
    expect(lots_of(PLAY.last, "R") + lots_of(PLAY.last, "C") > 0, "nothing grew along the avenue in nine months")
    leave_city()
  end)

  case("rosetta_density_stage_census.street_frontage_high_density", function()
    if not fresh({ { "R", 12, 16, 15, 44 }, { "I", 7, 16, 10, 40 } }) then return end
    step_net("Street", 11, 16, 11, 50, "street")
    step_zone(3, 12, 16, 15, 44, "zone.R")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    look("m0")
    run_months(1, 9)
    leave_city()
  end)
end)
