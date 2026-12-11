-- scenarios/diff/rosetta2_education_tier_stack.lua: education buildings stacked tier by tier in one town, so the
--   education quotient and the education budget answer each tier's coverage and upkeep on top of the ones below it.
--   elementary_only: the small K-8 school alone, four months;
--   elementary_plus_high_school: the K-8 school and the large 9-12 high school, four months;
--   full_stack: the K-8 school, the high school, the small library and the science and history museum, four months.
--   Every lot records its PlaceLot answer, what it cost (the funds before and after, paused) and the departments
--   whose ideal funding or expenses it changed, with the change. Each month records the snapshot (EQ, HQ, LE, money,
--   population, lots), the funds, the month net, and per education department its dump record and the full and
--   current sums of its line items. The differences between the cases isolate each tier.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta2_education_tier_stack.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- The tiers: { catalog lot (PLAY.LOTS role or exemplar name), top row beside the east road, tag }.
local ELEMENTARY = { "school", 9, "elementary" }
local HIGH = { "CV4x3_9-12LargeSchool", 13, "high_school" }
local LIBRARY = { "library", 19, "library" }
local MUSEUM = { "CV2x3_ScienceHistoryArtMuseum", 23, "museum" }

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

-- The departments the education lots changed, in one sorted list.
local EDU = { keys = {}, seen = {} }

-- One education lot beside the east road: its answer, its cost and its upkeep.
local function place(tier)
  local lot = lot_named(PLAY.LOTS[tier[1]] or tier[1])
  if not expect(lot ~= nil, "no catalog lot for " .. tier[1]) then return end
  local before = dept_table()
  local f0 = play_funds()
  try_lot(tier[1], 21 - lot.w, tier[2], 0, tier[3])
  local f1 = play_funds()
  if f0 ~= nil and f1 ~= nil then value(tier[3] .. ".cost", f0 - f1) end
  local keys = changed(tier[3], before, dept_table())
  local i = 1
  while keys[i] do
    if not EDU.seen[keys[i]] then
      EDU.seen[keys[i]] = true
      table.insert(EDU.keys, keys[i])
    end
    i = i + 1
  end
  table.sort(EDU.keys)
end

-- Per education department: its dump record and the sums of its line items (full = at 100 percent, current = at
-- its slider).
local function dept_values(tag)
  local want = {}
  local i = 1
  while EDU.keys[i] do
    want[EDU.keys[i]] = { full = 0, current = 0 }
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
  while EDU.keys[i] do
    value(tag .. ".lines." .. EDU.keys[i], want[EDU.keys[i]].full .. " " .. want[EDU.keys[i]].current)
    i = i + 1
  end
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    value(tag .. ".eq", tostring(s.eq))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
    expect(snapnum(s, "eq") >= 0, tag .. ": negative education quotient")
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
-- with a tower at 17,6; the education lots go west of the east road (x 17..20), one tier per row band.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  EDU.keys, EDU.seen = {}, {}
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 40, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  return true
end

local function stack(tiers)
  local i = 1
  while tiers[i] do
    place(tiers[i])
    i = i + 1
  end
  value("education.departments", table.concat(EDU.keys, ","))
end

main(function()
  case("rosetta2_education_tier_stack.elementary_only", function()
    if not town() then return end
    stack({ ELEMENTARY })
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_education_tier_stack.elementary_plus_high_school", function()
    if not town() then return end
    stack({ ELEMENTARY, HIGH })
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)

  case("rosetta2_education_tier_stack.full_stack", function()
    if not town() then return end
    stack({ ELEMENTARY, HIGH, LIBRARY, MUSEUM })
    look("m0")
    if run_months(1, 4) then leave_city() end
  end)
end)
