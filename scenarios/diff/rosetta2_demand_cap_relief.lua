-- scenarios/diff/rosetta2_demand_cap_relief.lua: parks, plazas and sports grounds beside the homes of a growing town,
--   and what they do to the demand caps, the RCI demand and the land value around them.
--   baseline: the town with no recreation lot, three months;
--   parks_and_plazas: two small flower gardens, a 2x2 green, a 2x2 and a 3x3 plaza, a small plaza and a
--     playground east of the homes, three months;
--   sports_grounds: a soccer field, a baseball field, a tennis court and a basketball court east of the homes
--     (the largest recreation lots of the catalog; the catalog has no stadium), three months.
--   Every lot records its PlaceLot answer and its cost (the funds before and after, paused). Each month records the
--   snapshot (dR1..dIHT, land value and its grids, money, population, lots), the funds, the month net, the dump's
--   demand cap records (R 00001810..30, C 00003800..30, I 00004800..00004c00) and the buildings of each zone.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_demand_cap_relief.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The demand cap ids of the demand simulator's dump records.
local CAPS = { ["00001810"] = true, ["00001820"] = true, ["00001830"] = true,
  ["00003800"] = true, ["00003810"] = true, ["00003820"] = true, ["00003830"] = true,
  ["00004800"] = true, ["00004900"] = true, ["00004a00"] = true, ["00004b00"] = true,
  ["00004c00"] = true }

-- The recreation lots of each case: { catalog lot, top-left x, top-left z, tag } east of the homes (x >= 16).
local PARKS = {
  { "park_small", 16, 16, "garden.a" }, { "park_small", 16, 17, "garden.b" },
  { "park", 17, 16, "greens" }, { "plaza", 16, 20, "plaza2" },
  { "playground", 18, 20, "playground" }, { "PZ1x1_Plaza1", 19, 20, "plaza1" },
  { "PZ3x3_Plaza3", 16, 23, "plaza3" },
}
local SPORTS = {
  { "PZ3x5_ParkSoccerField", 16, 16, "soccer" }, { "PZ1x2_ParkTennisCourt1", 19, 16, "tennis" },
  { "PZ3x3_ParkBaseBall1", 16, 22, "baseball" }, { "Pz1x1_ParkBasketball1", 19, 22, "basketball" },
}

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

-- The demand cap records of the dump as values.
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
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".buildings.C", count("Building", 7, 16, 10, 26))
  value(tag .. ".buildings.I", count("Building", 7, 30, 10, 44))
  caps(tag)
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".dR", snapnum(s, "dR1") + snapnum(s, "dR2") + snapnum(s, "dR3"))
    value(tag .. ".landvalue", tostring(s.landvalue))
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

-- Coal plant 9..12 x 12..15, road x = 11, homes east of it, shops and light industry west of it, a pipe under the
-- homes and a tower.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(4, 7, 16, 10, 26, "zone.C")
  step_zone(8, 7, 30, 10, 44, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

-- Places every lot of `list`; the case expects at least one of them placed.
local function recreation(list)
  local placed = 0
  local i = 1
  while list[i] do
    local e = list[i]
    local f0 = play_funds()
    if try_lot(e[1], e[2], e[3], 0, e[4]) then placed = placed + 1 end
    local f1 = play_funds()
    if f0 ~= nil and f1 ~= nil then value(e[4] .. ".cost", f0 - f1) end
    i = i + 1
  end
  value("recreation.placed", placed)
  expect(placed > 0, "no recreation lot was placed")
end

main(function()
  case("rosetta2_demand_cap_relief.baseline", function()
    if not town() then return end
    look("m0")
    if run_months(1, 3) then leave_city() end
  end)

  case("rosetta2_demand_cap_relief.parks_and_plazas", function()
    if not town() then return end
    recreation(PARKS)
    look("m0")
    if run_months(1, 3) then leave_city() end
  end)

  case("rosetta2_demand_cap_relief.sports_grounds", function()
    if not town() then return end
    recreation(SPORTS)
    look("m0")
    if run_months(1, 3) then leave_city() end
  end)
end)
