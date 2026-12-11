-- scenarios/diff/sim_d8_funding.lua: the department funding sliders and the monthly budget lines.
-- The original's department budget clamps a requested funding percentage between zero and the
-- department's maximum allowed percentage; setting the same value again changes nothing, and a
-- department with fixed funding ignores the call. Each line item's expense is its ideal monthly
-- funding times the percentage (rounded). The city has a coal plant, a road, zones and a pipe so
-- that the departments have real line items; each case sets sliders and the budget records
-- (department totals and line count), the month's income and expense and the funds are compared
-- every month.
--   all_half: every department at 50% from month 1.
--   all_zero: every department at 0%, then back to 100% after month 3 (the restore month).
--   all_over: every department at 120%, above the normal 100% (clamped by the maximum).
--   one_dept: only one department to 80%, and the same value set twice.
-- Run: tools/sc4diff.py scenarios/diff/sim_d8_funding.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt); every recorded case is gated.
original_gate({
  "sim_d8_funding.all_half",
  "sim_d8_funding.all_zero",
  "sim_d8_funding.all_over",
  "sim_d8_funding.one_dept",
})

-- Every department of the budget (the funding sliders), as the dump lists them.
local DEPTS = { "09188f42", "09188f4c", "28f55a9f", "2a5a723f", "4a4155ab", "4a538cc6", "6a4119f0",
  "6a42a8f5", "8910bc8a", "8a416368", "8a4260a6", "a2963983", "a2963984", "aa4014b4", "aa538cb3",
  "c921ceea", "c921ceeb", "ea59717a" }

local function dept_ids()
  local ids = {}
  local i = 1
  while DEPTS[i] do
    ids[i] = tonumber(DEPTS[i], 16)
    i = i + 1
  end
  return ids
end

-- The budget as the dump shows it: every department record and the number of its line items.
local function budget_values(tag)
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
  local lines = 0
  for line in f:lines() do
    if string.find(line, "^dept ") then value(tag .. ".dept." .. string.sub(line, 6, 13), line) end
    if string.find(line, "^line ") then lines = lines + 1 end
  end
  value(tag .. ".lines", lines)
  f:close()
end

-- One look: the snapshot, the funds, the month lines of the dump and the budget records.
local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  budget_values(tag)
  return s
end

-- Plays `n` months from month `first`; stops (without failing) when the date no longer moves.
local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      value("stopped.m" .. k, "the date did not move")
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

local function new_city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  return true
end

local function bond(tag, amount)
  local ok, borrowed = port("bond", amount)
  value(tag, tostring(ok) .. " " .. tostring(borrowed) .. " funds " .. tostring(play_funds()))
  return ok
end

-- Coal plant at 9,12, road x = 11, residential x 12..15, light industry x 7..10, a water tower.
local function base_city()
  if not new_city() then return false end
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("sim_d8_funding.all_half", function()
    if not base_city() then return end
    look("m0")
    step_funding(dept_ids(), 0.5, "half")
    look("set")
    run_months(1, 6)
    leave_city()
  end)
  case("sim_d8_funding.all_zero", function()
    if not base_city() then return end
    look("m0")
    step_funding(dept_ids(), 0, "zero")
    look("set")
    if not run_months(1, 3) then return end
    step_funding(dept_ids(), 1, "restore")
    look("restored")
    run_months(4, 7)
    leave_city()
  end)
  case("sim_d8_funding.all_over", function()
    if not base_city() then return end
    look("m0")
    step_funding(dept_ids(), 1.2, "over")
    look("set")
    run_months(1, 6)
    leave_city()
  end)
  case("sim_d8_funding.one_dept", function()
    if not base_city() then return end
    look("m0")
    step_funding({ tonumber("09188f4c", 16) }, 0.8, "eighty")
    look("set")
    step_funding({ tonumber("09188f4c", 16) }, 0.8, "again")
    look("again")
    run_months(1, 6)
    leave_city()
  end)
end)
