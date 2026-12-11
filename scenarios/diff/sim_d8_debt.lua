-- scenarios/diff/sim_d8_debt.lua: a city that runs short of money with no guard.
-- Normal scenarios top the funds up with a bond or a deposit; here PLAY.debt switches that guard
-- off so that the original's own behaviour with an empty treasury is compared: income only from
-- the (here zero) taxes, expenses from the department budgets and the bond payments. The runs
-- stop when the date stops, so they are short; what the original does once the funds are gone is
-- recorded, not predicted.
--   zero_tax: every tax at 0% on a city with services and no bond: the funds are recorded each month.
--   bonds_zero_tax: five bonds taken first (fewer if the game refuses some), then taxes at 0%: the
--     bond payments are charged on top of the department expenses.
--   full_funding: taxes at 0% with every department at the highest slider the harness sets (150%;
--     the department clamps it to its own maximum) to compare the month expense of overspending.
-- Run: tools/sc4diff.py scenarios/diff/sim_d8_debt.lua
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
original_gate({ "sim_d8_debt.zero_tax", "sim_d8_debt.bonds_zero_tax", "sim_d8_debt.full_funding" })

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

local function base_city()
  if not new_city() then return false end
  PLAY.debt = true
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("sim_d8_debt.zero_tax", function()
    if not base_city() then return end
    step_taxes({ all = 0 }, "taxes0")
    look("m0")
    run_months(1, 10)
    PLAY.debt = nil
    leave_city()
  end)
  case("sim_d8_debt.bonds_zero_tax", function()
    if not base_city() then return end
    local k = 1
    while k <= 5 do
      bond("bond" .. k, 10000)
      k = k + 1
    end
    step_taxes({ all = 0 }, "taxes0")
    look("m0")
    run_months(1, 10)
    PLAY.debt = nil
    leave_city()
  end)
  case("sim_d8_debt.full_funding", function()
    if not base_city() then return end
    step_taxes({ all = 0 }, "taxes0")
    step_funding(dept_ids(), 1.5, "high")
    look("m0")
    run_months(1, 10)
    PLAY.debt = nil
    leave_city()
  end)
end)
