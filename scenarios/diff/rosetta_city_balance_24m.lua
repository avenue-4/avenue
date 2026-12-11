-- scenarios/diff/rosetta_city_balance_24m.lua: a full-service town played for two years with a reading every month,
--   so a small drift in any simulator compounds into the treasury, the population, the demand and the advisors'
--   messages and shows up in the month it starts.
--   full_service_24m: power, water, a precinct, a fire station, a clinic and a school, homes, shops and industry;
--     24 months untouched;
--   second_year_expansion_24m: the same town; at the start of the second year (a fixed schedule, nothing read to
--     decide) the three residential tax rates are set to 10 percent, the school is funded at 110 percent, two
--     parks and a bus station are added, and it plays on to month 24.
--   Every month records the snapshot (money, population, RCI demand, power and water, crime, EQ/HQ/LE, land value,
--   lots, the mayor rating, the advisors' messages, the rewards and the histories), the funds, every budget row
--   (month, year-to-date and estimates) and the buildings per zone. Both binaries must stay solvent and populated.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_city_balance_24m.lua
-- sc4test: timeout 1800
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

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

-- The departments whose ideal funding or expenses grew between two tables, sorted.
local function grown(before, after)
  local keys = {}
  for k, v in pairs(after) do
    local b = before[k] or { 0, 0 }
    if v[1] > b[1] or v[2] > b[2] then table.insert(keys, k) end
  end
  table.sort(keys)
  return keys
end

-- Every `budget <row> <value>` record of the dump as a value.
local function budget_rows(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return end
  local f = io.open(path, "r")
  if not f then return end
  for line in f:lines() do
    local _, _, k, v = string.find(line, "^budget (%S+) (%S+)")
    if k then value(tag .. ".budget." .. k, v) end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  value(tag .. ".buildings.I", count("Building", 7, 6, 10, 40))
  value(tag .. ".buildings.C", count("Building", 17, 28, 20, 40))
  budget_rows(tag)
  if s then expect(snapnum(s, "pop") >= 0, tag .. ": negative population") end
  return s
end

-- Coal plant 7..10 x 2..5, roads x = 11 and x = 21 (z 6..40), homes 12..15, light industry 7..10, a pipe at
-- x = 16 with a tower at 17,6, the four civic lots beside the east road (rows 9..23) and shops on 17..20 x 28..40
-- facing the east road. Returns the school's departments.
local function town()
  if not play_new_city("Timbuktu", "small") then return nil end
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
  local rows = { { "police", 9 }, { "fire", 13 }, { "clinic", 17 } }
  local i = 1
  while rows[i] do
    local lot = lot_named(PLAY.LOTS[rows[i][1]])
    step_lot(rows[i][1], 21 - lot.w, rows[i][2], 0, rows[i][1])
    i = i + 1
  end
  local before = dept_table()
  local school = lot_named(PLAY.LOTS.school)
  step_lot("school", 21 - school.w, 21, 0, "school")
  local keys = grown(before, dept_table())
  value("school.departments", table.concat(keys, ","))
  step_zone(4, 17, 28, 20, 40, "zoneC")
  return keys
end

-- Months first..last, a look each; the end of each year expects a solvent, populated town.
local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    local s = look(string.format("m%02d", k))
    if s and math.mod(k, 12) == 0 then
      expect(snapnum(s, "pop") > 0, "no population at month " .. k)
      expect((play_funds() or 1) > 0, "the treasury is empty at month " .. k)
    end
    k = k + 1
  end
  return true
end

main(function()
  case("rosetta_city_balance_24m.full_service_24m", function()
    if not town() then return end
    look("m00")
    if run_months(1, 24) then leave_city() end
  end)

  case("rosetta_city_balance_24m.second_year_expansion_24m", function()
    local school = town()
    if not school then return end
    look("m00")
    if not run_months(1, 12) then return end
    step_taxes({ [0] = 10, [1] = 10, [2] = 10 }, "tax.r_up")
    local i = 1
    while school[i] do
      value("school.funding." .. school[i], tostring(port("set_funding", tonumber(school[i], 16), 1.1)))
      i = i + 1
    end
    try_lot("park", 17, 24, 0, "park.a")
    try_lot("park", 19, 24, 0, "park.b")
    try_lot("bus_station", 20, 27, 0, "bus")
    look("expanded")
    if run_months(13, 24) then leave_city() end
  end)
end)
