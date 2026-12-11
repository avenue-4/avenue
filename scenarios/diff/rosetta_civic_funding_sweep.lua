-- scenarios/diff/rosetta_civic_funding_sweep.lua: the funding sliders of four civic departments (police, fire,
--   health, education) moved to different levels at the same time, in a town where all four stand.
--   latin_square_rotation: four stages of two months; in each stage every department sits on a different level of
--     0, 50, 100 and 120 percent and the levels rotate between stages, so each department sees every level once
--     while the other three sit elsewhere;
--   overfund_ladder: all four at 120, then 150, then 200 percent, a month each, then back to 100 (what the
--     original keeps of a level above its slider's top is recorded, not assumed);
--   zero_then_max: all four at 0 percent for two months (strike conditions), then straight to 120 percent for three.
--   Each look records the snapshot (crime, EQ, HQ, LE, money), the funds, the answer of every set_funding call and,
--   per department, its dump record and the full and current sums of its line items.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_civic_funding_sweep.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local ROLES = { "police", "fire", "clinic", "school" }
local ROWS = { police = 9, fire = 13, clinic = 17, school = 21 }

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

-- Per department of `keys`: its dump record and the sums of its line items (full = what the department would
-- cost at 100 percent, current = what it costs at its slider).
local function dept_values(tag, keys)
  local want = {}
  local i = 1
  while keys[i] do
    want[keys[i]] = { full = 0, current = 0 }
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
  while keys[i] do
    value(tag .. ".lines." .. keys[i], want[keys[i]].full .. " " .. want[keys[i]].current)
    i = i + 1
  end
end

-- The departments each civic role created: { role = { key, ... } }, and every key in one sorted list.
local DEPT = { by_role = {}, all = {} }

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".net", snapnum(s, "month_income") - snapnum(s, "month_expense"))
    expect(snapnum(s, "pop") >= 0, tag .. ": negative population")
  end
  dept_values(tag, DEPT.all)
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

-- Coal plant 7..10 x 2..5, roads x = 11 and x = 21, residential 12..15, light industry 7..10, a pipe at x = 16
-- with a tower, then the four civic lots beside the east road, one at a time so each one's departments are known.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  DEPT.by_role, DEPT.all = {}, {}
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  step_net("Pipe", 16, 6, 16, 40, "pipe")
  step_lot("tower", 17, 6, 0, "tower")
  local seen = {}
  local i = 1
  while ROLES[i] do
    local role = ROLES[i]
    local before = dept_table()
    local lot = lot_named(PLAY.LOTS[role])
    step_lot(role, 21 - lot.w, ROWS[role], 0, role)
    local keys = grown(before, dept_table())
    value(role .. ".departments", table.concat(keys, ","))
    DEPT.by_role[role] = keys
    local j = 1
    while keys[j] do
      if not seen[keys[j]] then
        seen[keys[j]] = true
        table.insert(DEPT.all, keys[j])
      end
      j = j + 1
    end
    i = i + 1
  end
  table.sort(DEPT.all)
  expect(DEPT.all[1] ~= nil, "no civic department grew when the four civic lots were placed")
  return true
end

-- Funding of one role's departments, each answer a value.
local function fund(role, fraction, tag)
  local keys = DEPT.by_role[role] or {}
  local i = 1
  while keys[i] do
    local ok = port("set_funding", tonumber(keys[i], 16), fraction)
    value(tag .. "." .. role .. "." .. keys[i], tostring(ok) .. " " .. fraction)
    i = i + 1
  end
end

local function fund_all(fraction, tag)
  local i = 1
  while ROLES[i] do
    fund(ROLES[i], fraction, tag)
    i = i + 1
  end
end

main(function()
  case("rosetta_civic_funding_sweep.latin_square_rotation", function()
    if not town() then return end
    look("m0")
    local levels = { 0, 0.5, 1.0, 1.2 }
    local stage, month = 0, 0
    while stage < 4 do
      local i = 1
      while ROLES[i] do
        fund(ROLES[i], levels[math.mod(i - 1 + stage, 4) + 1], "stage" .. (stage + 1))
        i = i + 1
      end
      look("stage" .. (stage + 1))
      if not run_months(month + 1, month + 2) then
        leave_city()
        return
      end
      month = month + 2
      stage = stage + 1
    end
    leave_city()
  end)

  case("rosetta_civic_funding_sweep.overfund_ladder", function()
    if not town() then return end
    look("m0")
    local ladder = { 1.2, 1.5, 2.0, 1.0 }
    local i = 1
    while ladder[i] do
      fund_all(ladder[i], "rung" .. i)
      look("rung" .. i)
      if not run_months(i, i) then break end
      i = i + 1
    end
    leave_city()
  end)

  case("rosetta_civic_funding_sweep.zero_then_max", function()
    if not town() then return end
    look("m0")
    fund_all(0, "zero")
    look("zero")
    if not run_months(1, 2) then return end
    fund_all(1.2, "max")
    look("max")
    run_months(3, 5)
    leave_city()
  end)
end)
