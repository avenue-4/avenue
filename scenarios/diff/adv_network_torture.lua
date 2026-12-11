-- scenarios/diff/adv_network_torture.lua: adversarial network placement, demolition and connectivity.
--   crossing_matrix: Road, Avenue, Street, Rail and OneWayRoad rows cross the main road; the crossing
--     tile is bulldozed and rebuilt, then 3 months of commute;
--   rebuild_loop: the same corridor built, bulldozed and rebuilt 5 times, the network count and the
--     commute checked after;
--   transit_hub_sever: subway, rail and bus stations on one hub, a link severed, then reconnected;
--   map_edge_networks: networks on the four borders of the map and demolitions that touch or cross
--     the boundary (the bounds checks must refuse or clip them without crashing).
--   Placements the game may refuse are recorded as values (status, cost), not expected; the
--   structural steps are. Gated on the original's recording.
-- Run: tools/sc4diff.py scenarios/diff/adv_network_torture.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
original_gate({ "adv_network_torture.crossing_matrix", "adv_network_torture.rebuild_loop", "adv_network_torture.transit_hub_sever", "adv_network_torture.map_edge_networks" })
use("play")

local NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12, Monorail = 9 }

-- A drag the game may refuse: status and funds taken are values, never failures.
local function try_net(kind, x1, z1, x2, z2, tag)
  guard()
  local before = play_funds()
  local st = call("PlaceNetwork", NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  local after = play_funds()
  value(tag .. ".status", tostring(st))
  if before ~= nil and after ~= nil then value(tag .. ".cost", before - after) end
  local n = count("Network", math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2))
  value(tag .. ".occupants", n)
  return st, n
end

-- A lot the game may refuse; the status is a value.
local function try_lot(role, x1, z1, tag)
  guard()
  local lot = lot_named(PLAY.LOTS[role] or role)
  if not expect(lot ~= nil, "no catalog lot for " .. role) then return nil end
  local ax, az = x1 + math.floor(lot.w / 2), z1 + math.floor(lot.d / 2)
  local st = call("PlaceLot", lot.id, ax, az, 0, false, false)
  frames(2)
  value(tag .. ".status", tostring(st) .. " " .. lot.name)
  value(tag .. ".buildings", count("Building", x1, z1, x1 + lot.w, z1 + lot.d))
  return st
end

-- A demolish whose status is a value; the occupants before and after are values too.
local function try_demolish(x1, z1, x2, z2, tag)
  local n0 = count("Network", math.max(x1, 0), math.max(z1, 0), math.min(x2, 63), math.min(z2, 63))
  local st, cost = call("Demolish", x1, z1, x2, z2, "None")
  frames(3)
  value(tag .. ".status", tostring(st) .. " " .. tostring(cost))
  value(tag .. ".network", tostring(n0) .. " -> " .. tostring(count("Network", math.max(x1, 0), math.max(z1, 0), math.min(x2, 63), math.min(z2, 63))))
  return st
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".taxinc", snapnum(s, "tax_income"))
    value(tag .. ".network", count("Network", 0, 0, 63, 63))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  return s
end

local function run_months(first, last, prefix)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look(prefix .. k)
    k = k + 1
  end
  return true
end

-- R at the north, C and I at the south of the road x = 11 (z 6..50), a power line beside the industry.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 50, "road")
  step_net("PowerLine", 6, 2, 6, 48, "powerline")
  step_zone(1, 12, 6, 15, 12, "zone.R")
  step_zone(4, 12, 40, 15, 47, "zone.C")
  step_zone(8, 7, 42, 10, 48, "zone.I")
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  return true
end

main(function()
  case("adv_network_torture.crossing_matrix", function()
    if not town() then return end
    look("m0")
    -- Five kinds of rows, each across the road x = 11.
    local rows = { { "Avenue", 14 }, { "Street", 22 }, { "Rail", 30 }, { "OneWayRoad", 38 }, { "Road", 26 } }
    local i = 1
    while rows[i] do
      try_net(rows[i][1], 8, rows[i][2], 20, rows[i][2], "row." .. rows[i][1])
      i = i + 1
    end
    look("crossed")
    -- The middle of the first crossing: three tiles of the road and the avenue bulldozed, then rebuilt.
    local before = count("Network", 9, 13, 13, 15)
    value("hub.before", before)
    expect(before ~= nil and before > 0, "no network at the crossing before the demolition")
    try_demolish(10, 13, 12, 15, "hub.demolish")
    local hole = count("Network", 11, 14, 11, 14)
    value("hub.hole", hole)
    expect_eq(hole, 0, "the bulldozed crossing tile still holds a network")
    try_net("Road", 11, 13, 11, 15, "hub.road")
    try_net("Avenue", 10, 14, 12, 14, "hub.avenue")
    local after = count("Network", 9, 13, 13, 15)
    value("hub.after", after)
    expect(after ~= nil and after > 0, "the crossing was not rebuilt")
    look("rebuilt")
    run_months(1, 3, "m")
    leave_city()
  end)

  case("adv_network_torture.rebuild_loop", function()
    if not town() then return end
    local base = count("Network", 0, 0, 63, 63)
    value("base.network", base)
    local cycle = 1
    while cycle <= 5 do
      local tag = "cycle" .. cycle
      try_demolish(11, 24, 11, 28, tag .. ".demolish")
      expect_eq(count("Network", 11, 25, 11, 27), 0, tag .. ": the interior of the corridor is not empty")
      local st = try_net("Road", 11, 24, 11, 28, tag .. ".rebuild")
      expect_eq(st, 0, tag .. ": the corridor was refused")
      cycle = cycle + 1
    end
    look("looped")
    expect_eq(count("Network", 0, 0, 63, 63), base, "the network count drifted over five rebuild cycles")
    -- The commute still works: the zones grow along the rebuilt road.
    if not run_months(1, 3, "m") then return end
    local s = look("final")
    expect(snapnum(s, "lots") > 0, "no lot grew along the rebuilt road")
    leave_city()
  end)

  case("adv_network_torture.transit_hub_sever", function()
    if not town() then return end
    -- A hub east of the road: rail, subway and light rail lines meet at stations.
    try_net("Rail", 20, 14, 20, 40, "rail")
    try_net("Subway", 24, 14, 24, 40, "subway")
    try_net("LightRail", 28, 14, 28, 40, "lightrail")
    try_lot("rail_station", 21, 20, "station.rail")
    try_lot("subway_station", 25, 20, "station.subway")
    try_lot("bus_station", 30, 20, "station.bus")
    try_net("Road", 16, 24, 19, 24, "link.road")
    look("m0")
    if not run_months(1, 2, "pre") then return end
    local whole = count("Network", 20, 14, 20, 40)
    value("rail.whole", whole)
    -- Sever the rail in the middle and the road link, then look at a month with the hub cut.
    try_demolish(20, 26, 20, 28, "sever.rail")
    try_demolish(17, 24, 18, 24, "sever.link")
    local cut = count("Network", 20, 14, 20, 40)
    value("rail.cut", cut)
    expect(whole ~= nil and whole > 0, "the rail line was never built")
    expect(cut ~= nil and whole ~= nil and cut < whole, "severing the rail did not remove any tile")
    look("severed")
    if not run_months(3, 4, "cut") then return end
    -- Reconnect.
    try_net("Rail", 20, 26, 20, 28, "reconnect.rail")
    try_net("Road", 17, 24, 18, 24, "reconnect.link")
    local back = count("Network", 20, 14, 20, 40)
    value("rail.back", back)
    expect(back ~= nil and cut ~= nil and back > cut, "reconnecting did not add rail tiles back")
    look("reconnected")
    run_months(5, 6, "post")
    leave_city()
  end)

  case("adv_network_torture.map_edge_networks", function()
    if not town() then return end
    local w, h = city_size()
    local x1, z1 = w - 1, h - 1
    value("edge.size", w .. "x" .. h)
    -- The four borders.
    try_net("Road", 0, 0, x1, 0, "north")
    try_net("Road", x1, 0, x1, z1, "east")
    try_net("Avenue", 0, z1, x1, z1, "south")
    try_net("Rail", 0, 0, 0, z1, "west")
    look("borders")
    -- Demolitions at the corners and across the boundary.
    try_demolish(0, 0, 3, 3, "demolish.corner.nw")
    try_demolish(x1 - 3, z1 - 3, x1, z1, "demolish.corner.se")
    try_demolish(-3, -3, 2, 2, "demolish.over.nw")
    try_demolish(x1 - 2, z1 - 2, x1 + 5, z1 + 5, "demolish.over.se")
    try_demolish(-5, 20, 4, 24, "demolish.over.west")
    -- Networks that start or end outside the map: only the status is compared.
    try_net("Road", -4, 30, 4, 30, "over.west")
    try_net("Road", x1 - 4, 30, x1 + 4, 30, "over.east")
    look("clipped")
    -- The city still runs after the boundary abuse.
    if not run_months(1, 2, "m") then return end
    local s = look("final")
    expect(snapnum(s, "lots") > 0, "the town stopped growing after the edge abuse")
    expect(count("Network", 0, 0, x1, z1) > 0, "the border networks left no tiles")
    leave_city()
  end)
end)
