-- E2E T37: one bond on a new tile, two months. What is compared between the binaries: the funds
-- right after the bond, what port("bond") reports as borrowed, and per month the funds, the
-- month's expense and income (the dump's month_expense includes the bond payment). The exact
-- payment is decided by the port-vs-original compare (feeds T13 / D04).
-- cSC4BudgetSimulator::IssueBond 0x100221fdc adds the amount to the funds and records the loan;
-- the monthly payment is charged with the month's budget. Runs unchanged in the original:
-- tools/sc4diff.py scenarios/diff/e2e_bond_month.lua

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "e2e_bond_month.new_tile" })

local BOND = 10000

main(function()
  case("e2e_bond_month.new_tile", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    snapshot("m0")
    local f0 = play_funds()
    value("funds.before", f0)
    local ok, borrowed = port("bond", BOND)
    value("bond.ok", tostring(ok))
    value("bond.borrowed", tostring(borrowed))
    local f1 = play_funds()
    value("funds.after_bond", f1)
    if f0 ~= nil and f1 ~= nil then value("funds.bond_delta", f1 - f0) end
    snapshot("bond")
    local prev = f1
    local month = 0
    while month < 2 do
      if not advance_month() then
        fail_at(1, "the date did not move in month " .. month)
        break
      end
      month = month + 1
      snapshot("m" .. month)
      local f = play_funds()
      value("funds.m" .. month, f)
      if prev ~= nil and f ~= nil then value("funds.delta.m" .. month, f - prev) end
      prev = f
      local s = PLAY.last
      if s then
        value("expense.m" .. month, s.month_expense)
        value("income.m" .. month, s.month_income)
      end
    end
    value("months", month)
    leave_city()
  end)
end)
