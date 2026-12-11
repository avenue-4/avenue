-- scenarios/diff/sim_d8_bonds.lua: the budget simulator's bonds.
--   one: a single bond on a new city. The loan amount is added to the funds at once and a fixed
--     monthly payment (an annuity over the loan term at the loan interest rate divided by twelve) is
--     charged from then on, so the month expense and the funds carry the payment.
--   several: bonds taken on different days of different months. Every bond is its own loan record
--     with its own payment and term; the monthly total is the sum of the payments of all open loans.
--   at_limit: bonds are asked for until the city is refused. The original refuses a bond when
--     the count of open loans reached the maximum outstanding count, when the bond is above the
--     per-bond limit, or when the total borrowed would pass the borrowing limit (per-bond limit
--     times the maximum count). Refused calls must change nothing; the payments of the accepted
--     ones go on.
--   oversize: a request of zero and one above the per-bond limit are both refused, then a
--     normal bond is accepted: a refusal must leave the funds and the loan list untouched.
-- Run: tools/sc4diff.py scenarios/diff/sim_d8_bonds.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt); each one, and every case before it, matches it.
original_gate({ "sim_d8_bonds.one", "sim_d8_bonds.several", "sim_d8_bonds.at_limit", "sim_d8_bonds.oversize" })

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

main(function()
  case("sim_d8_bonds.one", function()
    if not new_city() then return end
    look("m0")
    bond("bond1", 10000)
    look("bond1")
    run_months(1, 6)
    leave_city()
  end)
  case("sim_d8_bonds.several", function()
    if not new_city() then return end
    look("m0")
    bond("bond1", 10000)
    look("bond1")
    if not run_months(1, 1) then return end
    bond("bond2", 10000)
    bond("bond3", 5000)
    look("bond23")
    if not run_months(2, 3) then return end
    bond("bond4", 10000)
    look("bond4")
    run_months(4, 8)
    leave_city()
  end)
  case("sim_d8_bonds.at_limit", function()
    if not new_city() then return end
    look("m0")
    local k = 1
    while k <= 8 do
      bond("try" .. k, 10000)
      k = k + 1
    end
    look("limit")
    run_months(1, 8)
    leave_city()
  end)
  case("sim_d8_bonds.oversize", function()
    if not new_city() then return end
    look("m0")
    bond("zero", 0)
    bond("huge", 25000)
    bond("huge2", 100000)
    look("refused")
    bond("normal", 10000)
    look("normal")
    run_months(1, 4)
    leave_city()
  end)
end)
