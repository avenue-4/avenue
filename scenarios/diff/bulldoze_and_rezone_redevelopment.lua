-- scenarios/diff/bulldoze_and_rezone_redevelopment.lua: a grown neighbourhood torn up in parts and zoned again.
--   selective_infrastructure_cut: a grown town loses its road, then its power plant, then its pipe, one per month;
--     the lots served by each must show the cut (power_prod, lots powered) and recover when it is rebuilt;
--   rezone_residential_to_commercial: grown low-density residential bulldozed, the same cells zoned medium and high
--     density commercial, 5 months of regrowth; the lots per class must move from R to C with no building left of
--     the old kind inside the box;
--   dezone_rebuild_cycle: the zone is removed with the bulldozer, the empty ground is checked (no building, no
--     zone, no road occupant), then the zone is placed again and grows.
-- Run: tools/sc4diff.py scenarios/diff/bulldoze_and_rezone_redevelopment.lua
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

local function bulldoze(x1, z1, x2, z2, tag)
  local b0 = count("Building", x1, z1, x2, z2)
  local n0 = count("Network", x1, z1, x2, z2)
  local st, cost = call("Demolish", x1, z1, x2, z2, "None")
  frames(3)
  value(tag .. ".status", tostring(st) .. " " .. tostring(cost))
  value(tag .. ".buildings", tostring(b0) .. " -> " .. tostring(count("Building", x1, z1, x2, z2)))
  value(tag .. ".network", tostring(n0) .. " -> " .. tostring(count("Network", x1, z1, x2, z2)))
  expect_eq(st, 0, "Demolish " .. tag)
end

local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 36, "zone.R")
  step_zone(8, 7, 40, 10, 50, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("bulldoze_and_rezone_redevelopment.selective_infrastructure_cut", function()
    if not town() then return end
    if not run_months(1, 3) then return end
    local s0 = look("grown")
    value("power_prod.grown", snapnum(s0, "power_prod"))
    bulldoze(11, 30, 11, 34, "road")
    if not run_months(4, 4) then return end
    bulldoze(9, 12, 12, 15, "plant")
    if not run_months(5, 5) then return end
    local s1 = look("no_plant")
    expect_eq(snapnum(s1, "power_prod"), 0, "the demolished plant still produces power")
    bulldoze(13, 20, 13, 30, "pipe")
    if not run_months(6, 6) then return end
    step_net("Road", 11, 30, 11, 34, "road2")
    step_lot("coal", 9, 12, 0, "plant2")
    step_net("Pipe", 13, 20, 13, 30, "pipe2")
    if not run_months(7, 9) then return end
    local s2 = look("rebuilt")
    if sc4test then expect(snapnum(s2, "power_prod") > 0, "the rebuilt plant produces no power") end
    leave_city()
  end)

  case("bulldoze_and_rezone_redevelopment.rezone_residential_to_commercial", function()
    if not town() then return end
    if not run_months(1, 4) then return end
    local r0 = look("before")
    value("lots.R.before", lots_of(r0, "R"))
    bulldoze(12, 16, 15, 26, "oldR")
    step_zone(5, 12, 16, 15, 21, "zone.C2")
    step_zone(6, 12, 22, 15, 26, "zone.C3")
    look("rezoned")
    expect_eq(count("Building", 12, 16, 15, 26), 0, "buildings left in the bulldozed box")
    if not run_months(5, 9) then return end
    local c1 = look("after")
    value("lots.C.after", lots_of(c1, "C"))
    leave_city()
  end)

  case("bulldoze_and_rezone_redevelopment.dezone_rebuild_cycle", function()
    if not town() then return end
    if not run_months(1, 3) then return end
    bulldoze(12, 16, 15, 36, "zoneR")
    -- Demolish removes the buildings only; the zone stays and would regrow, so it is removed too.
    step_zone(0, 12, 16, 15, 36, "dezone")
    look("cleared")
    expect_eq(count("Building", 12, 16, 15, 36), 0, "buildings left after clearing")
    if sc4test then
      expect_eq(port("cell", 14, 20), "empty", "cell 14,20 is not empty after clearing the zone")
    end
    if not run_months(4, 5) then return end
    expect_eq(count("Building", 12, 16, 15, 36), 0, "something grew on the cleared, unzoned ground")
    step_zone(2, 12, 16, 15, 36, "zone.R2")
    if not run_months(6, 9) then return end
    look("regrown")
    leave_city()
  end)
end)
