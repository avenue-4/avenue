-- scenarios/diff/rosetta2_health_clinic_vs_hospital.lua: the small and the large health building in the same town,
--   so life expectancy, the health quotient and the health budget answer each one's coverage and upkeep.
--   clinic_only: the urgent care clinic alone, four months;
--   hospital_only: the large medical center alone, four months;
--   both_then_half_funded: the clinic and the medical center together; after month 2 every health department
--     they changed is funded at 50 percent for two more months.
--   Every lot records its PlaceLot answer, its cost (the funds before and after, paused) and the departments whose
--   ideal funding or expenses it changed, with the change. Each month records the snapshot (LE, HQ, EQ, money,
--   population, lots), the funds, the month net and per health department its dump record and the full and current
--   sums of its line items.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_health_clinic_vs_hospital.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- { catalog lot (PLAY.LOTS role), top row beside the east road, tag }.
local CLINIC = { "clinic", 9, "clinic" }
local HOSPITAL = { "hospital", 13, "hospital" }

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

-- The departments whose figures changed between two tables, sorted; each change is a value.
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
  return keys
end

local HEALTH = { keys = {}, seen = {} }

local function place(spec)
  local lot = lot_named(PLAY.LOTS[spec[1]] or spec[1])
  if not expect(lot ~= nil, "no catalog lot for " .. spec[1]) then return end
  local before = dept_table()
  local f0 = play_funds()
  try_lot(spec[1], 21 - lot.w, spec[2], 0, spec[3])
  local f1 = play_funds()
  if f0 ~= nil and f1 ~= nil then value(spec[3] .. ".cost", f0 - f1) end
  local keys = changed(spec[3], before, dept_table())
  local i = 1
  while keys[i] do
    if not HEALTH.seen[keys[i]] then
      HEALTH.seen[keys[i]] = true
      table.insert(HEALTH.keys, keys[i])
    end
    i = i + 1
  end
  table.sort(HEALTH.keys)
  value("health.departments", table.concat(HEALTH.keys, ","))
end

-- Per health department: its dump record and the full and current sums of its line items.
local function dept_values(tag)
  local want = {}
  local i = 1
  while HEALTH.keys[i] do
    want[HEALTH.keys[i]] = { full = 0, current = 0 }
    i = i + 1
  end
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return end
  local f = io.open(path, "r")
  if not f then return end
  for line in f:lines() do
    local _, _, k = string.find(line, "^dept (%x+) ")
    if k and want[k] then value(tag .. ".dept." .. k, line) end
    local _, _, lk, full, cur = string.find(line, "^line (%x+) %x+ .-full=(%S+) current=(%S+)")
    if lk and want[lk] then
      want[lk].full = want[lk].full + (tonumber(full) or 0)
      want[lk].current = want[lk].current + (tonumber(cur) or 0)
    end
  end
  f:close()
  i = 1
  while HEALTH.keys[i] do
    value(tag .. ".lines." .. HEALTH.keys[i], want[HEALTH.keys[i]].full .. " " .. want[HEALTH.keys[i]].current)
    i = i + 1
  end
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".le_hq", tostring(s.le) .. " " .. tostring(s.hq))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
    expect(snapnum(s, "le") >= 0, tag .. ": negative life expectancy")
  end
  dept_values(tag)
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
-- with a tower at 17,6; the health lots go west of the east road (x 17..20).
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  HEALTH.keys, HEALTH.seen = {}, {}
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
  case("rosetta2_health_clinic_vs_hospital.clinic_only", function()
    if not town() then return end
    place(CLINIC)
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_health_clinic_vs_hospital.hospital_only", function()
    if not town() then return end
    place(HOSPITAL)
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_health_clinic_vs_hospital.both_then_half_funded", function()
    if not town() then return end
    place(CLINIC)
    place(HOSPITAL)
    look("m0")
    if not run_months(1, 2) then return end
    local i = 1
    while HEALTH.keys[i] do
      local ok = port("set_funding", tonumber(HEALTH.keys[i], 16), 0.5)
      value("half." .. HEALTH.keys[i], tostring(ok))
      i = i + 1
    end
    look("half")
    if run_months(3, 4) then leave_city() end
  end)
end)
