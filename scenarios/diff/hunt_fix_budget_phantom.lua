-- scenarios/diff/hunt_fix_budget_phantom.lua: the budget line of a building type after its last
-- building is gone, with the department's funding slider moved off 100%.
-- When a locally funded civic building is placed, the original's department budget adds the
-- building's cost to the line item of its building type (full expenses) and the slider's share of
-- it to the current expenses. When the building is demolished it takes the stored cost back out,
-- but the line item itself stays in the department as an empty line (full, current and income all
-- zero); once the department has no funded building left and no ideal funding, the slider goes
-- back to 100%. Every month the department recomputes the current expenses of its building lines
-- from the live buildings and pulls the slider back when they drift. A community budget fix (live
-- play only) drops such empty building-type lines and rebuilds full expenses from the live
-- buildings each month; with fixes off the port must keep exactly the original's lines and
-- slider values, which this file records every month (every department and line row of the
-- budget, the funds and the month's expense) before and after the demolition.
--   kiosks_demolished: two police kiosks, police slider at 60%, both demolished after month 2.
--   clinic_overfunded: one clinic, health slider at 120%, demolished after month 2.
--   kiosk_rebuilt: one kiosk, demolished after month 2 and placed again after month 4 (the same
--     building type comes back to the empty line).
-- Run: tools/sc4diff.py scenarios/diff/hunt_fix_budget_phantom.lua
-- Arguments: the prelude's, region:<name> (Timbuktu).
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt).
original_gate({
  "hunt_fix_budget_phantom.clinic_overfunded",
  "hunt_fix_budget_phantom.kiosk_rebuilt",
  "hunt_fix_budget_phantom.kiosks_demolished",
})

-- { department key = { ideal, expenses } } read from the dump's department records.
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

-- The departments whose ideal funding or expenses grew between two tables (the department of the
-- building just placed).
local function grown(before, after)
  local keys = {}
  for k, v in pairs(after) do
    local b = before[k] or { 0, 0 }
    if v[1] > b[1] or v[2] > b[2] then table.insert(keys, k) end
  end
  table.sort(keys)
  return keys
end

-- Funding fraction for every department in `keys` (recorded).
local function set_funding(keys, fraction)
  local i = 1
  while keys[i] do
    local ok = port("set_funding", tonumber(keys[i], 16), fraction)
    value("funding." .. keys[i], tostring(ok) .. " " .. tostring(fraction))
    i = i + 1
  end
  if not keys[1] then value("funding.none", "no department grew") end
end

-- Every department and line row of the dump as values keyed by their ids (a line that exists on
-- one side only shows as a missing key), plus the number of each.
local function budget_rows(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".budget", "no dump")
    return
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".budget", "dump unreadable")
    return
  end
  local depts, lines = 0, 0
  for line in f:lines() do
    local _, _, d = string.find(line, "^dept (%x+) ")
    if d then
      depts = depts + 1
      value(tag .. ".dept." .. d, line)
    end
    local _, _, ld, li = string.find(line, "^line (%x+) (%x+) ")
    if ld then
      lines = lines + 1
      value(tag .. ".line." .. ld .. "." .. li, line)
    end
  end
  f:close()
  value(tag .. ".depts", depts)
  value(tag .. ".lines", lines)
end

-- The values compared every month.
local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".est_expenses", snapnum(s, "est_expenses"))
  value(tag .. ".pop", snapnum(s, "pop"))
  budget_rows(tag)
  return s
end

-- Coal plant (7..10 x 2..5), road x=11, a second road x=19 for the civic lots east of the houses,
-- residential zone 12..15 and industrial zone 7..10 (z 6..40). Returns the department table taken
-- before any civic building is placed.
local function build_town()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 19, 6, 19, 40, "road2")
  step_zone(1, 12, 6, 15, 40, "zoneR")
  step_zone(8, 7, 6, 10, 40, "zoneI")
  return dept_table()
end

-- One case: a new town, civic lots `lots` ({ role, x, z }, all facing the road x=19), the
-- department that grew set to `fraction`, `months` months; the lots are demolished after month
-- `gone` and, when `back` is given, placed again after month `back`.
local function play(name, lots, fraction, gone, back, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    local before = build_town()
    local i = 1
    while lots[i] do
      step_lot(lots[i][1], lots[i][2], lots[i][3], 3, "civic" .. i)
      i = i + 1
    end
    local keys = grown(before, dept_table())
    value("departments", table.getn(keys))
    set_funding(keys, fraction)
    look("m00")
    local k = 1
    while k <= months do
      if k == gone + 1 then
        i = 1
        while lots[i] do
          step_demolish(lots[i][2], lots[i][3], lots[i][2] + 1, lots[i][3] + 1, "demolish" .. i)
          i = i + 1
        end
        look("gone")
      end
      if back and k == back + 1 then
        i = 1
        while lots[i] do
          step_lot(lots[i][1], lots[i][2], lots[i][3], 3, "again" .. i)
          i = i + 1
        end
        look("back")
      end
      if not advance_month() then
        note("month " .. k .. " did not complete")
        break
      end
      look(string.format("m%02d", k))
      k = k + 1
    end
    leave_city()
  end)
end

main(function()
  play("hunt_fix_budget_phantom.kiosks_demolished", { { "kiosk", 20, 20 }, { "kiosk", 20, 24 } }, 0.6, 2, nil, 6)
  play("hunt_fix_budget_phantom.clinic_overfunded", { { "clinic", 20, 20 } }, 1.2, 2, nil, 6)
  play("hunt_fix_budget_phantom.kiosk_rebuilt", { { "kiosk", 20, 20 } }, 0.6, 2, 4, 7)
end)
