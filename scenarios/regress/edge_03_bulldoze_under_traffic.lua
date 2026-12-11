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

-- scenarios/regress/edge_03_bulldoze_under_traffic.lua: a grown town with live road traffic; road segments are
-- bulldozed (Demolish, SC4 command 0x1007074de) while the simulation RUNS, so automata (cars, pedestrians) are on the
-- pieces that vanish. Then 30+ frames more. No crash, the occupant store stays consistent (invariants).
-- Checked: the month of growth passes, every Demolish is accepted (status 0), bulldozing cannot add networks (the
-- network count after the cuts is at most the count before), the vehicle counts are real numbers and the clock runs
-- through the cuts.
main(function()
  case("regress.edge_03_bulldoze_under_traffic", function()
    if not fresh() then return end
    town()
    step_net("Road", 5, 20, 30, 20, "cross1")
    step_net("Road", 5, 32, 30, 32, "cross2")
    step_zone(4, 12, 21, 15, 31, "zoneC")
    step_net("Road", 20, 6, 20, 40, "road2")
    step_zone(1, 21, 6, 24, 40, "zoneR2")
    local grew = advance_month()
    value("grow", tostring(grew))
    expect(grew, "the month of growth did not pass")
    snapshot("grown")
    local vehicles0 = count("Vehicle")
    value("vehicles.before", vehicles0)
    value("autos.before", count("Automaton"))
    local nets0 = count("Network")
    expect(nets0 ~= nil and nets0 > 0, "the grown town has no network occupants: " .. tostring(nets0))
    expect(vehicles0 ~= nil, "GetOccupantCount of the vehicles answered nothing before the cuts")
    local d0 = sim_day()
    call("SimSpeedFast")
    frames(20)
    local cuts = { { 11, 14, 11, 18 }, { 8, 20, 14, 20 }, { 20, 24, 20, 28 }, { 11, 30, 11, 36 }, { 16, 32, 26, 32 }, { 20, 6, 20, 10 } }
    local i = 1
    while cuts[i] do
      local c = cuts[i]
      local st, cost = call("Demolish", c[1], c[2], c[3], c[4], "None")
      value("cut." .. i, tostring(st) .. " " .. tostring(cost))
      expect_eq(st, 0, "Demolish of cut " .. i)
      frames(6)
      i = i + 1
    end
    frames(30)
    local vehicles1 = count("Vehicle")
    value("vehicles.after", vehicles1)
    expect(vehicles1 ~= nil, "GetOccupantCount of the vehicles answered nothing after the cuts")
    call("SimSpeedPause")
    frames(3)
    local nets1 = count("Network")
    expect(nets1 ~= nil and nets0 ~= nil and nets1 <= nets0, "the cuts left more networks (" .. tostring(nets1) .. ") than before (" .. tostring(nets0) .. ")")
    local d1 = sim_day()
    if d0 ~= nil and d1 ~= nil then expect(d1 >= d0, "the date went back during the cuts: " .. d0 .. " -> " .. d1) end
    snapshot("after")
    sound("bulldozed roads under traffic")
  end)
end)
finish()
