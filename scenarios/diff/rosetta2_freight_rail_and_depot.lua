-- scenarios/diff/rosetta2_freight_rail_and_depot.lua: an industrial town whose freight has no way out of the city,
--   then a rail line to the map edge with and without a freight station, so the industrial demand, the demand
--   caps, the freight traffic and the industry's growth answer the edge connection the station gives the freight.
--   road_only_control: industry, homes and a spur road where the station would stand; no rail, four months;
--   rail_edge_with_station: the same town, a rail line along x = 20 from the map edge (z = 0) to row 40 and the
--     freight station between the spur road and the rail, four months;
--   rail_edge_no_station: the rail line to the edge without the station, four months.
--   Every placement records its answer, its cost (the funds before and after, paused) and its occupants; each month
--   records the snapshot (dIR..dIHT, the traffic grids by hash, network counts, money, population, lots), the funds,
--   the dump's industrial demand cap records and the buildings of the industry, the homes and the station's lot.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_freight_rail_and_depot.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local NET_NUMBERS = { OneWayRoad = 10, DirtRoad = 11, GroundHighway = 12, Monorail = 9 }

-- The industrial demand cap ids of the demand simulator's dump records.
local CAPS = { ["00004800"] = true, ["00004900"] = true, ["00004a00"] = true, ["00004b00"] = true,
  ["00004c00"] = true }

-- PlaceNetwork whose answer is only recorded (a refusal is the original's answer, compared like any value).
local function try_net(kind, x1, z1, x2, z2, tag)
  guard()
  local f0 = play_funds()
  local st, cost = call("PlaceNetwork", NET_NUMBERS[kind] or kind, x1, z1, x2, z2, false)
  frames(2)
  local f1 = play_funds()
  value(tag, tostring(st) .. " " .. tostring(cost) .. " " .. x1 .. "," .. z1 .. "-" .. x2 .. "," .. z2)
  if f0 ~= nil and f1 ~= nil then value(tag .. ".funds_delta", f0 - f1) end
  value(tag .. ".occupants", count("Network", math.min(x1, x2), math.min(z1, z2), math.max(x1, x2), math.max(z1, z2)))
  return st == 0
end

-- PlaceLot of a catalog lot whose site the original has not answered yet: the status and the buildings in its
-- footprint are recorded, nothing is expected. true when it was placed.
local function try_lot(role, x1, z1, facing, tag)
  local lot = lot_named(PLAY.LOTS[role] or role)
  if not expect(lot ~= nil, "no catalog lot for " .. role) then return false end
  facing = facing or 0
  local w, d = lot.w, lot.d
  if facing == 1 or facing == 3 then w, d = d, w end
  if w < 1 then w = 1 end
  if d < 1 then d = 1 end
  local st = call("PlaceLot", lot.id, x1 + math.floor(w / 2), z1 + math.floor(d / 2), facing, false, false)
  frames(2)
  value(tag, tostring(st) .. " " .. lot.name .. " " .. x1 .. "," .. z1 .. " " .. w .. "x" .. d)
  value(tag .. ".buildings", count("Building", x1, z1, x1 + w - 1, z1 + d - 1))
  return st == 0
end

-- The industrial demand cap records of the dump as values.
local function caps(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return end
  local f = io.open(path, "r")
  if not f then return end
  for line in f:lines() do
    local _, _, id = string.find(line, "^demand (%x+) ")
    if id and CAPS[id] then value(tag .. ".cap." .. id, line) end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.I", count("Building", 7, 6, 10, 40))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 20))
  value(tag .. ".buildings.station", count("Building", 17, 24, 19, 25))
  value(tag .. ".rail", count("Network", 20, 0, 20, 40))
  caps(tag)
  if s then
    value(tag .. ".dI", snapnum(s, "dIR") + snapnum(s, "dID") + snapnum(s, "dIM") + snapnum(s, "dIHT"))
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

-- Coal plant 7..10 x 2..5, road x = 11 (z 6..40), industry x 7..10 (z 6..40), homes x 12..15 (z 6..20) and a spur
-- road along row 23 from the main road to x = 19, north of the station's site (17..19 x 24..25).
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_zone(8, 7, 6, 10, 40, "zone.I")
  step_zone(1, 12, 6, 15, 20, "zone.R")
  step_net("Road", 11, 23, 19, 23, "spur")
  return true
end

-- The rail line from the north map edge down x = 20; the case expects it laid.
local function rail()
  expect(try_net("Rail", 20, 0, 20, 40, "rail"), "the rail line to the map edge was not laid")
end

-- The freight station west of the rail, south of the spur road, with its cost.
local function station()
  guard()
  local f0 = play_funds()
  try_lot("freight_station", 17, 24, 0, "station")
  local f1 = play_funds()
  if f0 ~= nil and f1 ~= nil then value("station.cost", f0 - f1) end
end

main(function()
  case("rosetta2_freight_rail_and_depot.road_only_control", function()
    if not town() then return end
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_freight_rail_and_depot.rail_edge_with_station", function()
    if not town() then return end
    rail()
    station()
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_freight_rail_and_depot.rail_edge_no_station", function()
    if not town() then return end
    rail()
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)
end)
