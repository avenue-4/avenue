-- scenarios/diff/sim_d7_costs.lua: ordinances expected to cost money, in an empty city.
--   Turning an ordinance on adds its one-time enactment money to a pending amount; the monthly
--   ordinance step first turns that pending amount into month income (positive) or month expense
--   (negative) and clears it, then adds the monthly money of every ordinance that is on and
--   available (a negative amount counts as expense, a positive one as income). Turning one off
--   adds its disenactment money to the pending amount the same way.
--   The size and sign of each ordinance's money come from its game data (a constant plus a
--   factor times a budget figure for some), so these cases record what the original books
--   rather than asserting a sign.
--   one: Smoke Detectors alone: lead month, two months on, off, two months after.
--   safety: Neighborhood Watch, Youth Curfew and Smoke Detectors together. Neighborhood Watch is
--           only available once the police simulator reports a non-zero figure.
--   health: CPR Training, Free Clinics and Pro-reading campaign together; Free Clinics and
--           Pro-reading read budget department figures for their monthly money.
--   Compared: ordinance availability and on state, funds, month expense and income each month.
-- Run: tools/sc4diff.py scenarios/diff/sim_d7_costs.lua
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
original_gate({ "sim_d7_costs.one", "sim_d7_costs.safety", "sim_d7_costs.health" })

-- Hex id of an ordinance from the catalog, by its name.
local function oid(name)
  local i = 1
  while SC4ORDINANCES[i] do
    if SC4ORDINANCES[i][1] == name then return tonumber(SC4ORDINANCES[i][2], 16) end
    i = i + 1
  end
  return nil
end

-- Names to ids; names missing from the catalog are skipped.
local function ids_of(names)
  local out = {}
  local i = 1
  while names[i] do
    local id = oid(names[i])
    if id then table.insert(out, id) end
    i = i + 1
  end
  return out
end

-- Records availability and on state of each ordinance as the game reports them.
local function states(ids, tag)
  local i = 1
  while ids[i] do
    local av, on = port("ordinance", ids[i])
    value(tag .. "." .. string.format("%08x", ids[i]), tostring(av) .. " " .. tostring(on))
    i = i + 1
  end
end

-- One month: advance, snapshot, and the month money and funds change.
local function month_step(n, prev)
  if not advance_month() then
    fail_at(1, "the date did not move in month " .. n)
    return prev, false
  end
  local s = snapshot("m" .. n)
  local f = play_funds()
  value("funds.m" .. n, f)
  if prev ~= nil and f ~= nil then value("funds.delta.m" .. n, f - prev) end
  if s then
    value("expense.m" .. n, s.month_expense)
    value("income.m" .. n, s.month_income)
  end
  return f, true
end

-- A new city; the ordinances in `names` go on (all at once) after `lead` quiet months, and off
-- again after `on_months` more months; then `tail` months more.
local function run(names, lead, on_months, tail)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  snapshot("m0")
  local ids = ids_of(names)
  states(ids, "avail0")
  local prev = play_funds()
  value("funds.m0", prev)
  local n = 0
  local ok = true
  while n < lead and ok do
    n = n + 1
    prev, ok = month_step(n, prev)
  end
  step_ordinances(ids, true, "on")
  states(ids, "after_on")
  snapshot("on")
  local k = 0
  while k < on_months and ok do
    k = k + 1
    n = n + 1
    prev, ok = month_step(n, prev)
  end
  step_ordinances(ids, false, "off")
  states(ids, "after_off")
  snapshot("off")
  k = 0
  while k < tail and ok do
    k = k + 1
    n = n + 1
    prev, ok = month_step(n, prev)
  end
  value("months", n)
  leave_city()
end

main(function()
  case("sim_d7_costs.one", function()
    run({ "Ordinance - Smoke Detectors" }, 1, 2, 2)
  end)
  case("sim_d7_costs.safety", function()
    run({ "Ordinance - Neighborhood Watch", "Ordinance - Youth Curfew", "Ordinance - Smoke Detectors" }, 1, 3, 3)
  end)
  case("sim_d7_costs.health", function()
    run({ "Ordinance - CPR Training", "Ordinance - Free Clinics", "Ordinance - Pro-reading campaign" }, 0, 3, 2)
  end)
end)
