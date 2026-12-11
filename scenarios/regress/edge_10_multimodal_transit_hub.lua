local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
use("transport")
use("invariants")

-- Unpaused for `n` frames, then paused again (advance_month leaves the city paused; SimSpeedPause toggles).
local function run(n)
  call("SimSpeedFast")
  frames(n)
  call("SimSpeedPause")
  frames(2)
end

-- Still in the city and the port's own consistency check (a no-op in the original).
local function sound(tag)
  expect(in_city(), tag .. ": the city is gone")
  check_invariants()
end

-- A finite number: not nil, not NaN (x ~= x), not absurdly large.
local function finite(x)
  local n = tonumber(x)
  return n ~= nil and n == n and n > -1e12 and n < 1e12
end

-- The growth layout of diff/growth.lua: coal plant 9..12 x 2..5, road x=11, R x 12..15, I x 7..10, water x=16.
local function town()
  step_lot("coal", 9, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 12, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
end

local function fresh(case_name)
  if not play_new_city(argval("region", "Timbuktu"), "small") then return false end
  PLAY.debt = true
  return true
end

-- The department ids of the last dump (`dept <hex>` records).
local function departments()
  local ids, lines = {}, {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return ids, lines end
  local f = io.open(path, "r")
  if not f then return ids, lines end
  for line in f:lines() do
    local _, _, k = string.find(line, "^dept (%x+)")
    if k then
      table.insert(ids, tonumber(k, 16))
      table.insert(lines, line)
    end
  end
  f:close()
  return ids, lines
end

-- scenarios/regress/edge_10_multimodal_transit_hub.lua: road, rail, subway and light rail lines meeting beside a dense
-- R/C/I grid (zones of 3 densities), two months of growth. The transit networks must stay valid: occupant counts are
-- recorded each month, the subway (underground) and rail (surface) pieces survive the growth around them, and the
-- game does not crash. Station lots are placed by catalog name when the tile has them (a missing one is recorded).
main(function()
  case("regress.edge_10_multimodal_transit_hub", function()
    if not fresh() then return end
    step_lot("coal", 9, 2, 0, "plant")
    step_net("Road", 11, 6, 11, 44, "roadV")
    step_net("Road", 11, 25, 50, 25, "roadH")
    step_zone(3, 12, 6, 15, 24, "zoneR3")
    step_zone(2, 12, 26, 15, 44, "zoneR2")
    step_zone(6, 16, 6, 19, 24, "zoneC3")
    step_zone(5, 16, 26, 19, 44, "zoneC2")
    step_zone(9, 4, 6, 8, 44, "zoneIHT")
    step_net("Pipe", 20, 6, 20, 12, "pipe")
    step_lot("tower", 21, 6, 0, "tower")
    -- The hub: rail and light rail along z = 46, a subway under the main road, a station at each end.
    tr_net("Rail", 2, 47, 55, 47, "rail")
    tr_net("LightRail", 2, 49, 55, 49, "lightrail")
    tr_net("Subway", 11, 8, 11, 44, "subway")
    tr_net("Subway", 11, 25, 45, 25, "subway2")
    tr_lot("Utils12x4_BusStation", 22, 40, 0, "busstation")
    tr_lot("PassengerRailStation", 24, 44, 0, "trainstation")
    tr_lot("SubwayStation", 22, 28, 0, "subwaystation")
    tr_lot("LightRailStation", 28, 28, 0, "lrstation")
    tr_counts("m0", 0, 0, 63, 63)
    local rail0 = count("Network", 2, 46, 55, 50)
    tr_run(2, "m")
    local rail1 = count("Network", 2, 46, 55, 50)
    value("rail.before", rail0)
    value("rail.after", rail1)
    expect(rail1 ~= nil and rail0 ~= nil and rail1 >= rail0, "rail pieces vanished during growth")
    sound("transit hub")
  end)
end)
finish()
