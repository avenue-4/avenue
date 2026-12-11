-- scenarios/diff/rosetta_bond_amortization_trace.lua: a bond's money followed month by month. A bond adds its
--   amount to the funds at once and is paid back by a fixed monthly payment (principal and interest) charged
--   with the month's other expenses until its term ends; the budget keeps month, year-to-date and estimated rows.
--   twelve_month_trace: one 25000 bond in a growing town, then twelve months (across a year end); every month the
--     funds, every budget row of the dump and the funds change against the month's net are recorded;
--   odd_amounts: bonds of 1, 999, 1001 and 12345 asked for in one paused frame, each answer and funds change
--     recorded (amounts the loan rules may round or refuse), then two months of payments;
--   mixed_sizes_stack: bonds of 5000, 20000 and 40000 taken in months 0, 1 and 2, so three annuities of different
--     size overlap; six months of payments.
--   No budget guard runs (the guard's own bonds would be a second loan to compare).
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_bond_amortization_trace.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Every `budget <row> <value>` record of the dump as a value, and the number of budget line items.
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
  local lines = 0
  for line in f:lines() do
    local _, _, k, v = string.find(line, "^budget (%S+) (%S+)")
    if k then value(tag .. ".budget." .. k, v) end
    if string.find(line, "^line ") then lines = lines + 1 end
  end
  f:close()
  value(tag .. ".lines", lines)
end

local LAST = { funds = nil }

local function look(tag)
  local s = snapshot(tag)
  local f = play_funds()
  value(tag .. ".funds", f)
  if s then
    local net = snapnum(s, "month_income") - snapnum(s, "month_expense")
    value(tag .. ".net", net)
    if f ~= nil and LAST.funds ~= nil then value(tag .. ".funds_change", f - LAST.funds) end
  end
  LAST.funds = f
  budget_rows(tag)
  return s
end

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

-- One bond; the answer and the funds change. true when it was granted.
local function bond(amount, tag)
  local f0 = play_funds()
  local ok, borrowed = port("bond", amount)
  local f1 = play_funds()
  value(tag, tostring(ok) .. " " .. tostring(borrowed))
  if f0 ~= nil and f1 ~= nil then value(tag .. ".funds_change", f1 - f0) end
  LAST.funds = f1
  return ok
end

-- Coal plant, road x = 11, homes and light industry, pipe and tower; no budget guard.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = true
  LAST.funds = nil
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("rosetta_bond_amortization_trace.twelve_month_trace", function()
    if not town() then return end
    look("m0")
    local f0 = play_funds()
    local ok = bond(25000, "bond")
    if ok and f0 ~= nil then
      expect(play_funds() > f0, "a granted bond did not raise the funds")
    end
    look("bonded")
    run_months(1, 12)
    leave_city()
  end)

  case("rosetta_bond_amortization_trace.odd_amounts", function()
    if not town() then return end
    look("m0")
    local f0 = play_funds()
    local amounts = { 1, 999, 1001, 12345 }
    local i = 1
    while amounts[i] do
      bond(amounts[i], "bond." .. amounts[i])
      i = i + 1
    end
    look("bonded")
    if f0 ~= nil and play_funds() ~= nil then
      expect(play_funds() >= f0, "asking for bonds lowered the funds")
    end
    run_months(1, 2)
    leave_city()
  end)

  case("rosetta_bond_amortization_trace.mixed_sizes_stack", function()
    if not town() then return end
    look("m0")
    bond(5000, "bond.m0")
    look("bond0")
    if not run_months(1, 1) then return end
    bond(20000, "bond.m1")
    look("bond1")
    if not run_months(2, 2) then return end
    bond(40000, "bond.m2")
    look("bond2")
    run_months(3, 8)
    leave_city()
  end)
end)
