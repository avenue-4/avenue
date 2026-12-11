-- scenarios/diff/adv_zoning_edge_abuse.lua: adversarial zoning and utility connectivity.
--   density_flip: one footprint zoned R low density, grown, dezoned, zoned C high density, grown, bulldozed
--     and zoned light industry; each stage must leave a clean footprint for the next;
--   isolated_islands: three plots without road, power or water; the road, then the power, then the water
--     are connected one at a time and growth must not appear before the plot is fully served;
--   pollution_tug_of_war: a coal plant beside a high density residential block, then parks around the
--     block, then the plant bulldozed; the land value must not fall when the plant goes.
--   Gated on the original's recording (evidence/original-snapshots/<case>.txt).
-- Run: tools/sc4diff.py scenarios/diff/adv_zoning_edge_abuse.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
original_gate({ "adv_zoning_edge_abuse.density_flip", "adv_zoning_edge_abuse.isolated_islands", "adv_zoning_edge_abuse.pollution_tug_of_war" })
use("play")

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".buildings", count("Building", 0, 0, 63, 63))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  return s
end

local function run_months(first, last, prefix)
  local k = first
  local s = nil
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return s
    end
    s = look(prefix .. k)
    k = k + 1
  end
  return s
end

-- A zone drag the game may refuse; the status is a value.
local function try_zone(zone, x1, z1, x2, z2, tag)
  guard()
  local st, cost = call("PlaceZone", zone, x1, z1, x2, z2)
  value(tag .. ".status", tostring(st) .. " " .. tostring(cost))
  return st
end

local function bulldoze(x1, z1, x2, z2, tag)
  local b0 = count("Building", x1, z1, x2, z2)
  local st, cost = call("Demolish", x1, z1, x2, z2, "None")
  frames(3)
  value(tag .. ".status", tostring(st) .. " " .. tostring(cost))
  value(tag .. ".buildings", tostring(b0) .. " -> " .. tostring(count("Building", x1, z1, x2, z2)))
  expect_eq(st, 0, "Demolish " .. tag)
end

-- Coal plant and a serviced road x = 11 (z 16..50) with its pipe and tower.
local function base_city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_net("Pipe", 13, 15, 13, 50, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("adv_zoning_edge_abuse.density_flip", function()
    if not base_city() then return end
    -- The footprint x 12..15, z 20..27 goes through four uses.
    step_zone(1, 12, 20, 15, 27, "zone.R1")
    look("m0")
    local s = run_months(1, 3, "r1")
    local r1 = count("Building", 12, 20, 15, 27)
    value("footprint.r1", r1)
    step_zone(0, 12, 20, 15, 27, "dezone")
    look("dezoned")
    s = run_months(4, 4, "dz")
    step_zone(6, 12, 20, 15, 27, "zone.C3")
    s = run_months(5, 7, "c3")
    value("footprint.c3", count("Building", 12, 20, 15, 27))
    bulldoze(12, 20, 15, 27, "clear")
    expect_eq(count("Building", 12, 20, 15, 27), 0, "the footprint still holds buildings after the bulldozer")
    try_zone(8, 12, 20, 15, 27, "zone.I3")
    run_months(8, 10, "i3")
    value("footprint.i", count("Building", 12, 20, 15, 27))
    s = look("final")
    expect(snapnum(s, "lots") > 0, "no lot exists in the town after the four zoning changes")
    leave_city()
  end)

  case("adv_zoning_edge_abuse.isolated_islands", function()
    if not base_city() then return end
    -- Three islands west of the road, far from any service: a (z 20..27) never gets a road, b (z 30..37) and
    -- c (z 40..47) get the road first, then the power, then the water.
    try_zone(1, 3, 20, 6, 27, "island.a")
    try_zone(1, 3, 30, 6, 37, "island.b")
    try_zone(1, 3, 40, 6, 47, "island.c")
    look("m0")
    run_months(1, 2, "bare")
    local bare = count("Building", 3, 20, 6, 47)
    value("islands.bare", bare)
    expect_eq(bare, 0, "buildings grew on zones with no road, power or water")
    -- 1: the road x = 7 beside b and c, joined to the main road.
    step_net("Road", 7, 28, 7, 48, "road.spur")
    step_net("Road", 8, 28, 10, 28, "road.link")
    run_months(3, 4, "road")
    local roaded = count("Building", 3, 20, 6, 47)
    value("islands.roaded", roaded)
    expect_eq(roaded, 0, "buildings grew with a road but without power")
    -- 2: a power line along the west edge of the islands, joined to the plant by the row z = 12.
    step_net("PowerLine", 2, 12, 2, 48, "power.west")
    step_net("PowerLine", 3, 12, 8, 12, "power.row")
    run_months(5, 6, "powered")
    value("islands.powered", count("Building", 3, 30, 6, 47))
    -- 3: water to the spur.
    step_net("Pipe", 8, 28, 8, 48, "water.spur")
    step_net("Pipe", 8, 28, 13, 28, "water.link")
    run_months(7, 9, "watered")
    value("islands.served", count("Building", 3, 30, 6, 47))
    local unserved = count("Building", 3, 20, 6, 27)
    value("islands.unserved", unserved)
    expect_eq(unserved, 0, "buildings grew on the island that never got a road")
    leave_city()
  end)

  case("adv_zoning_edge_abuse.pollution_tug_of_war", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    -- A high density block with a coal plant right beside it.
    step_lot("coal", 9, 12, 0, "plant")
    step_net("Road", 11, 16, 11, 40, "road")
    step_zone(3, 12, 16, 15, 36, "zone.R3")
    step_net("Pipe", 13, 15, 13, 36, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    look("m0")
    local polluted = run_months(1, 4, "coal")
    local lv_polluted = snapnum(polluted, "landvalue")
    value("landvalue.polluted", lv_polluted)
    -- Parks and a plaza around the block.
    step_lot("park", 16, 16, 0, "park1")
    step_lot("park", 16, 22, 0, "park2")
    step_lot("plaza", 16, 28, 0, "plaza1")
    step_lot("park_small", 12, 37, 0, "park3")
    local parked = run_months(5, 7, "parks")
    local lv_parked = snapnum(parked, "landvalue")
    value("landvalue.parked", lv_parked)
    -- The plant goes.
    bulldoze(9, 12, 12, 15, "plant")
    local clean = run_months(8, 11, "clean")
    local lv_clean = snapnum(clean, "landvalue")
    value("landvalue.clean", lv_clean)
    value("landvalue.path", tostring(lv_polluted) .. " -> " .. tostring(lv_parked) .. " -> " .. tostring(lv_clean))
    expect(lv_clean > lv_polluted, "the land value did not rise after the polluter went and the parks came")
    leave_city()
  end)
end)
