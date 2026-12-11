-- scenarios/diff/bridges_tunnels_tolls.lua: toll booths and highways on the commute between R and I/C, 6 months.
--   toll_booth_commute_revenue: a road toll booth on the only road between R and I;
--   avenue_toll_booth: an avenue (Avenue network) with its toll booth instead of the road one;
--   highway_and_ramp_commute: a ground highway beside the road, linked to it, R to C/I;
--   demolish_toll_and_rebuild: the road toll booth demolished at month 3 and the road rebuilt.
--   Placements the game may refuse are recorded as values (status, funds taken), not expected; the
--   structural steps (zones, the road) are. Each month: funds, net, tax income, demand sums, 19 grids.
-- Run: tools/sc4diff.py scenarios/diff/bridges_tunnels_tolls.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "bridges_tunnels_tolls.avenue_toll_booth", "bridges_tunnels_tolls.demolish_toll_and_rebuild", "bridges_tunnels_tolls.highway_and_ramp_commute", "bridges_tunnels_tolls.toll_booth_commute_revenue" })

local NUMBERS = { GroundHighway = 12, Avenue = 6, Highway = 2, Road = 0 }

-- A drag the game may refuse: status and funds taken are values, never failures.
local function try_net(kind, x1, z1, x2, z2, tag)
  local before = play_funds()
  local st = call("PlaceNetwork", NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  local after = play_funds()
  value(tag .. ".status", tostring(st))
  if before ~= nil and after ~= nil then value(tag .. ".cost", before - after) end
  value(tag .. ".occupants", count({ "Network" }, math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
  return st
end

-- A toll booth lot placed on a network cell; the original may refuse it, so the status is a value.
local function try_toll(name, x, z, facing, tag)
  local lot = lot_named(name)
  if not expect(lot ~= nil, "no catalog lot " .. name) then return end
  local before = play_funds()
  local st = call("PlaceLot", lot.id, x, z, facing or 0, false, false)
  frames(2)
  local after = play_funds()
  value(tag .. ".status", tostring(st))
  if before ~= nil and after ~= nil then value(tag .. ".cost", before - after) end
  value(tag .. ".buildings", count("Building", x - 2, z - 2, x + 2, z + 2))
end

-- R at the north end, Cs and I at the south end of one road, so every commute crosses the middle.
local function build_town(road_kind)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 7, 2, 0, "plant")
  step_net(road_kind or "Road", 11, 6, 11, 50, "road")
  step_zone(1, 12, 6, 15, 17, "zone.R1")
  step_zone(2, 12, 18, 15, 23, "zone.R2")
  step_zone(4, 12, 40, 15, 47, "zone.Cs")
  step_zone(8, 7, 36, 10, 50, "zone.ID")
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  return true
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".taxinc", snapnum(s, "tax_income"))
    value(tag .. ".dR", snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
    value(tag .. ".dC", snapnum(s, "dCs1") + snapnum(s, "dCs2") + snapnum(s, "dCs3") + snapnum(s, "dCo2") + snapnum(s, "dCo3"))
    value(tag .. ".dI", snapnum(s, "dIR") + snapnum(s, "dID") + snapnum(s, "dIM") + snapnum(s, "dIHT"))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  return s
end

local function run_months(last, at)
  local k = 1
  while k <= last do
    if at and at[k] then at[k]() end
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return
    end
    look("m" .. k)
    k = k + 1
  end
end

main(function()
  case("bridges_tunnels_tolls.toll_booth_commute_revenue", function()
    if not build_town("Road") then return end
    try_toll("Utils1x1_TollBooth_road", 11, 28, 0, "toll")
    look("m0")
    run_months(6)
    leave_city()
  end)
  case("bridges_tunnels_tolls.avenue_toll_booth", function()
    if not build_town("Avenue") then return end
    try_toll("Utils2x1_TollBooth_avenue", 11, 28, 0, "toll")
    look("m0")
    run_months(6)
    leave_city()
  end)
  case("bridges_tunnels_tolls.highway_and_ramp_commute", function()
    if not build_town("Road") then return end
    try_net("GroundHighway", 20, 6, 20, 50, "highway")
    try_net("Road", 16, 30, 19, 30, "link.north")
    try_net("Road", 16, 48, 19, 48, "link.south")
    try_toll("Utils2x1_TollBooth_groundhighway", 20, 28, 0, "toll")
    look("m0")
    run_months(6)
    leave_city()
  end)
  case("bridges_tunnels_tolls.demolish_toll_and_rebuild", function()
    if not build_town("Road") then return end
    try_toll("Utils1x1_TollBooth_road", 11, 28, 0, "toll")
    look("m0")
    run_months(6, {
      [3] = function()
        local st, cost = call("Demolish", 11, 27, 11, 29, "None")
        value("demolish.toll", tostring(st) .. " " .. tostring(cost))
        frames(2)
        value("demolish.toll.buildings", count("Building", 9, 25, 13, 31))
        step_net("Road", 11, 26, 11, 30, "rebuild.road")
      end,
    })
    leave_city()
  end)
end)
