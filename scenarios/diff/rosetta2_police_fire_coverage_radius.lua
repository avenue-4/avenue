-- scenarios/diff/rosetta2_police_fire_coverage_radius.lua: a small and a large police station and fire station on
--   the same sites of the same town, so the coverage each one throws over the homes (the crime grid, the crimes
--   per month, the land value) and what each one costs are compared size against size.
--   no_stations: the town with no safety building, three months;
--   small_stations: the 4-car local precinct and the 2-engine fire station house, three months;
--   large_stations: the deluxe precinct and the 4-engine fire station house on the same rows, three months.
--   Every lot records its PlaceLot answer, its cost (the funds before and after, paused) and the departments whose
--   ideal funding or expenses it changed, with the change. Each month records the snapshot (crime average and
--   monthly crimes, the crime and land value grids by hash, land value, money, population, lots), the funds, the
--   month net and the buildings of the homes near and far from the stations.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_police_fire_coverage_radius.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- { catalog lot (PLAY.LOTS role or exemplar name), top row beside the east road, tag }.
local SMALL = { { "police", 9, "police" }, { "fire", 14, "fire" } }
local LARGE = { { "CV3x4_DeluxePrecinct", 9, "police" }, { "CV3x2_4engineStationHouse", 14, "fire" } }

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

-- The department table of the dump: { key = { ideal, expenses } }.
local function dept_table()
  local t = {}
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return t end
  local f = io.open(path, "r")
  if not f then return t end
  for line in f:lines() do
    local _, _, k, ideal, exp = string.find(line, "^dept (%x+) .- ideal=(%S+) expenses=(%S+)")
    if k then t[k] = { tonumber(ideal) or 0, tonumber(exp) or 0 } end
  end
  f:close()
  return t
end

-- The departments whose figures changed between two tables, each change as a value.
local function changed(tag, before, after)
  local keys = {}
  for k, v in pairs(after) do
    local b = before[k] or { 0, 0 }
    if v[1] ~= b[1] or v[2] ~= b[2] then table.insert(keys, k) end
  end
  table.sort(keys)
  local i = 1
  while keys[i] do
    local k = keys[i]
    local b = before[k] or { 0, 0 }
    value(tag .. ".upkeep." .. k, (after[k][1] - b[1]) .. " " .. (after[k][2] - b[2]))
    i = i + 1
  end
  value(tag .. ".departments", table.concat(keys, ","))
end

-- Places the stations of `list` west of the east road; the case expects at least one of them placed.
local function stations(list)
  local placed = 0
  local i = 1
  while list[i] do
    local e = list[i]
    local lot = lot_named(PLAY.LOTS[e[1]] or e[1])
    if expect(lot ~= nil, "no catalog lot for " .. e[1]) then
      local before = dept_table()
      local f0 = play_funds()
      if try_lot(e[1], 21 - lot.w, e[2], 0, e[3]) then placed = placed + 1 end
      local f1 = play_funds()
      if f0 ~= nil and f1 ~= nil then value(e[3] .. ".cost", f0 - f1) end
      changed(e[3], before, dept_table())
    end
    i = i + 1
  end
  expect(placed > 0, "no safety building was placed")
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.near", count("Building", 12, 6, 15, 20))
  value(tag .. ".buildings.far", count("Building", 12, 21, 15, 40))
  value(tag .. ".buildings.I", count("Building", 7, 6, 10, 40))
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".crime", tostring(s.crime) .. " " .. tostring(s.crimes))
    expect(snapnum(s, "crime") >= 0, tag .. ": negative crime")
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

-- Coal plant 7..10 x 2..5, roads x = 11 and x = 21 (z 6..40), homes 12..15, light industry 7..10, a pipe at x = 16
-- with a tower at 17,6; the stations go west of the east road (x 17..20) on rows 9.. and 14...
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 40, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  return true
end

main(function()
  case("rosetta2_police_fire_coverage_radius.no_stations", function()
    if not town() then return end
    look("m0")
    if run_months(1, 3) then leave_city() end
  end)

  case("rosetta2_police_fire_coverage_radius.small_stations", function()
    if not town() then return end
    stations(SMALL)
    look("m0")
    if run_months(1, 3) then leave_city() end
  end)

  case("rosetta2_police_fire_coverage_radius.large_stations", function()
    if not town() then return end
    stations(LARGE)
    look("m0")
    if run_months(1, 3) then leave_city() end
  end)
end)
